pub(crate) static PLAN_TEST: Mutex<()> = Mutex::new(());
use super::*;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
const ZIP: &[u8] = include_bytes!("../../../../idls/154.0.8030.0.zip");

#[test]
fn archived_versions_load_and_match_their_filenames() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../idls");
    let default = std::fs::read_to_string(dir.join("default.txt")).unwrap();
    let mut found = false;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "zip") {
            let bytes = std::fs::read(&path).unwrap();
            let plan = IdlPackage::from_bytes(&bytes).unwrap();
            assert_eq!(path.file_stem().unwrap(), plan.chromium_version());
            found |= plan.chromium_version() == default.trim();
        }
    }
    assert!(found, "missing default IDL archive");
}

#[test]
fn window_154_native_routes_and_last_lease() {
    let _guard = PLAN_TEST.lock().unwrap();
    let package = IdlPackage::from_bytes(ZIP).unwrap();
    assert_eq!(
        (package.interface_count(), package.definition_count()),
        (1306, 1596)
    );
    let plans: Vec<_> = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| ResolvedPlan::from_bytes(ZIP).unwrap()))
            .collect();
        jobs.into_iter().map(|job| job.join().unwrap()).collect()
    });
    let plan = &plans[0];
    assert_eq!(
        format!("{:x}", Sha256::digest(format!("{plan:?}"))),
        "e1a2c11c670f12ec507b16f601223ae61ed5b626386c7155b1a90cd5bb36a3d7"
    );
    assert!(plans.iter().all(|other| Arc::ptr_eq(plan, other)));
    assert_eq!(
        plan.globals.iter().map(|g| g.key).collect::<Vec<_>>(),
        [0, 1, 2, 9, 5, 6, 4, 7, 3, 8]
    );
    assert_eq!((plan.interface_count(), plan.member_count()), (917, 9888));
    // Independent D1 snapshot: LE constructor IDs followed by callback/setter pairs.
    let mut hash = Sha256::new();
    for i in &plan.interfaces {
        hash.update(i.constructor.to_le_bytes());
    }
    // D1 supplied prototype tags outside the member table.
    for m in plan.members.iter().filter(|m| {
        !(m.destination == view::Destination::Prototype && m.kind == view::Kind::ToStringTag)
    }) {
        hash.update(m.callback.to_le_bytes());
        hash.update(m.setter.to_le_bytes());
    }
    assert_eq!(
        format!("{:x}", hash.finalize()),
        "11df902710734655a70b57201639aadf741ea1c5b0fda224bb0f3f93c16accde"
    );
    let weak = Arc::downgrade(plan);
    drop(plans);
    assert!(weak.upgrade().is_none());
}

#[test]
fn rejects_corrupt_or_inconsistent_packages() {
    for n in [0, 29, 1000, ZIP.len() - 1] {
        assert!(IdlPackage::from_bytes(&ZIP[..n]).is_err());
    }
    let mut bad = ZIP.to_vec();
    bad[2000] ^= 1;
    assert!(IdlPackage::from_bytes(&bad).is_err());
    let package = IdlPackage::from_bytes(ZIP).unwrap();
    let mut env = package.exposure().unwrap();
    env.chromium_version = "155.0.0.0".into();
    assert!(linker::build(&package, &env).is_err());
    env.chromium_version = package.chromium.clone();
    env.bindings.idl_sha256 = "0".repeat(64);
    assert!(linker::build(&package, &env).is_err());
}

#[test]
fn rejects_wrong_version_even_with_valid_crc() {
    let mut bytes = ZIP.to_vec();
    let size = archive::u32_at(&bytes, 18) as usize;
    let start = 30 + archive::u16_at(&bytes, 26) as usize;
    let manifest = &mut bytes[start..start + size];
    let field = b"\"version\":3";
    let last = manifest
        .windows(field.len())
        .position(|v| v == field)
        .unwrap()
        + field.len()
        - 1;
    manifest[last] = b'2';
    let crc = crc32fast::hash(manifest).to_le_bytes();
    let central = archive::u32_at(&bytes, bytes.len() - 6) as usize;
    bytes[14..18].copy_from_slice(&crc);
    bytes[central + 16..central + 20].copy_from_slice(&crc);
    assert!(
        IdlPackage::from_bytes(&bytes)
            .unwrap_err()
            .to_string()
            .contains("unsupported manifest")
    );
}

#[test]
fn exposure_order_affects_plan() {
    let _guard = PLAN_TEST.lock().unwrap();
    let first = ResolvedPlan::from_bytes(ZIP).unwrap();
    let second = ResolvedPlan::from_bytes(ZIP).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    let mut data: serde_json::Value =
        serde_json::from_slice(&archive::entries(ZIP).unwrap()[2]).unwrap();
    data["bindings"]["realms"][0]["interfaces"]["Navigator"]["prototype"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let other = linker::build(
        &IdlPackage::from_bytes(ZIP).unwrap(),
        &Exposure::parse(&serde_json::to_vec(&data).unwrap()).unwrap(),
    )
    .unwrap();
    assert_ne!(first.objects, other.objects);
}
#[test]
fn rejects_missing_observations() {
    let input =
        br#"{"format":"pyv8c-exposure","schema_version":1,"chromium_version":"154.0.8030.0"}"#;
    assert!(Exposure::parse(input).is_err());
}

#[test]
fn property_fidelity_plan_carries_chrome_install_semantics() {
    let _guard = PLAN_TEST.lock().unwrap();
    let plan = ResolvedPlan::from_bytes(ZIP).unwrap();
    let name = |offset: u32| {
        let tail = &plan.strings[offset as usize..];
        std::str::from_utf8(&tail[..tail.iter().position(|byte| *byte == 0).unwrap()]).unwrap()
    };
    let interface = |target: &str| {
        plan.interfaces
            .iter()
            .find(|item| name(item.name) == target)
            .unwrap()
    };
    use view::{CallTarget, InstallPhase, TemplatePolicy};
    assert_eq!(
        interface("HTMLButtonElement").template_policy,
        TemplatePolicy::Deferred
    );
    assert_eq!(
        interface("HTMLElement").template_policy,
        TemplatePolicy::Realm
    );
    for item in &plan.interfaces {
        match item.template_policy {
            TemplatePolicy::Session => {
                assert_eq!(item.target, CallTarget::Policy);
                if item.parent >= 0 {
                    assert_eq!(
                        plan.interfaces[item.parent as usize].template_policy,
                        TemplatePolicy::Session
                    );
                }
                let start = item.template_first as usize;
                for &offset in &plan.template_rows[start..start + item.template_count as usize] {
                    let member = &plan.members[item.first as usize + usize::from(offset)];
                    assert_ne!(member.target, CallTarget::Native);
                    assert_ne!(member.set_target, CallTarget::Native);
                }
            }
            TemplatePolicy::Deferred => {
                assert_eq!(item.phase, InstallPhase::DeferredConstructor);
                assert_eq!(item.target, CallTarget::Policy);
                assert_eq!(item.template_count, 0);
            }
            TemplatePolicy::Realm => {}
        }
    }
    for target in ["AbortController", "Document", "Element", "NodeFilter"] {
        let item = interface(target);
        if target == "NodeFilter" {
            assert_eq!(item.shape, 1);
            assert_eq!(item.prototype_flags, 0);
        } else {
            assert_eq!(item.shape, 0);
            assert_eq!(item.prototype_flags, 7);
        }
    }
    let member = |target: &str, kind: view::Kind| {
        let item = interface(target);
        plan.members[item.first as usize..item.first as usize + item.count as usize]
            .iter()
            .find(|entry| entry.kind == kind)
            .unwrap()
    };
    assert_eq!(
        name(member("NodeList", view::Kind::Iterator).value),
        "values"
    );
    assert_eq!(
        name(member("CSSStyleDeclaration", view::Kind::Iterator).value),
        "values"
    );
    assert_eq!(
        name(member("Headers", view::Kind::Iterator).value),
        "entries"
    );
    assert_eq!(
        name(member("ReadableStream", view::Kind::AsyncIterator).value),
        "values"
    );
    assert_eq!(
        name(member("FileSystemDirectoryHandle", view::Kind::AsyncIterator).value),
        "entries"
    );
    for target in ["Document", "DocumentFragment", "DocumentType", "Element"] {
        let item = interface(target);
        let rows = &plan.members[item.first as usize..item.first as usize + item.count as usize];
        assert!(
            rows.iter()
                .any(|entry| entry.kind == view::Kind::Unscopables)
        );
        assert!(rows.iter().any(|entry| entry.unscopable != 0));
    }
}

#[test]
fn native_operations_use_their_registered_adapter() {
    let _guard = PLAN_TEST.lock().unwrap();
    use view::{AdapterKind as Adapter, CallTarget};
    let plan = ResolvedPlan::from_bytes(ZIP).unwrap();
    let lookup = |owner: &str, key: &str| {
        let interface = plan
            .interfaces
            .iter()
            .find(|item| name(&plan, item.name) == owner)
            .unwrap();
        plan.members[interface.first as usize..interface.first as usize + interface.count as usize]
            .iter()
            .find(|member| name(&plan, member.name) == key)
            .unwrap()
    };
    for key in ["onunhandledrejection", "onrejectionhandled"] {
        assert_eq!(lookup("Window", key).adapter, Adapter::Event);
    }
    for key in ["promise", "reason"] {
        assert_eq!(lookup("PromiseRejectionEvent", key).adapter, Adapter::Event);
    }
    for key in ["dispatchEvent", "addEventListener", "removeEventListener"] {
        let member = lookup("EventTarget", key);
        assert_eq!(member.target, CallTarget::Native);
        assert_eq!(member.adapter, Adapter::Event);
    }
    for item in &plan.members {
        if name(&plan, item.name) == "queueMicrotask" {
            assert_eq!(item.target, CallTarget::Native);
            assert_eq!(item.adapter, Adapter::Event);
        }
    }
    for key in ["setTimeout", "setInterval", "clearTimeout", "clearInterval"] {
        assert_eq!(lookup("Window", key).adapter, Adapter::Timer);
    }
    assert_eq!(lookup("Performance", "now").adapter, Adapter::Performance);
    assert_eq!(
        lookup("Performance", "timeOrigin").adapter,
        Adapter::Performance
    );
    for (owner, key) in [
        ("Window", "fetch"),
        ("Response", "text"),
        ("AbortController", "signal"),
        ("AbortController", "abort"),
        ("AbortSignal", "aborted"),
        ("AbortSignal", "reason"),
    ] {
        let member = lookup(owner, key);
        assert_eq!(member.target, CallTarget::Native);
        assert_eq!(member.adapter, Adapter::Resource);
    }
    let response = plan
        .interfaces
        .iter()
        .find(|i| name(&plan, i.name) == "Response")
        .unwrap();
    let mut json = plan.members
        [response.first as usize..response.first as usize + response.count as usize]
        .iter()
        .filter(|m| name(&plan, m.name) == "json");
    assert_eq!(json.next().unwrap().adapter, Adapter::Unused);
    assert_eq!(json.next().unwrap().adapter, Adapter::Resource);
    for (owner, key, expected) in [
        ("Document", "createElement", Adapter::Element),
        ("Document", "readyState", Adapter::Element),
        ("Document", "URL", Adapter::Element),
        ("Document", "documentURI", Adapter::Element),
        ("Document", "currentScript", Adapter::Element),
        ("Document", "defaultView", Adapter::Document),
        ("HTMLIFrameElement", "contentWindow", Adapter::Frame),
        ("Node", "nodeType", Adapter::Element),
        ("Node", "textContent", Adapter::Element),
        ("Element", "tagName", Adapter::Element),
        ("Node", "appendChild", Adapter::Element),
        ("HTMLScriptElement", "text", Adapter::Element),
        ("HTMLScriptElement", "textContent", Adapter::Element),
        ("HTMLScriptElement", "innerText", Adapter::Element),
        ("MutationObserver", "observe", Adapter::Observer),
    ] {
        assert_eq!(lookup(owner, key).adapter, expected);
    }
    for (owner, key, code) in [
        ("Response", "status", 108),
        ("Response", "url", 109),
        ("Response", "bodyUsed", 116),
        ("Document", "implementation", 48),
        ("DOMImplementation", "createHTMLDocument", 49),
        ("Document", "title", 157),
        ("Element", "classList", 145),
        ("DOMTokenList", "add", 152),
        ("Node", "childNodes", 140),
        ("Element", "children", 141),
        ("Document", "children", 141),
        ("NodeList", "length", 142),
        ("HTMLCollection", "length", 142),
        ("NodeList", "item", 143),
        ("HTMLCollection", "item", 143),
        ("HTMLCollection", "namedItem", 144),
        ("Element", "getAttributeNames", 139),
        ("Document", "createTextNode", 137),
        ("CharacterData", "substringData", 138),
        ("Document", "dir", 121),
        ("Node", "contains", 123),
        ("Node", "hasChildNodes", 124),
        ("Document", "getElementById", 23),
    ] {
        let member = lookup(owner, key);
        assert_eq!(member.callback, code);
        assert_eq!(member.adapter, Adapter::Element);
        assert_eq!(member.target, CallTarget::Native);
    }
    assert_eq!(lookup("Document", "dir").setter, 122);
    for row in &plan.members {
        assert_eq!(
            row.adapter != Adapter::Unused,
            row.target == CallTarget::Native
        );
    }
}

#[test]
fn fixed_extension_batches_are_typed_and_side_effect_free() {
    let _guard = PLAN_TEST.lock().unwrap();
    let plan = ResolvedPlan::from_bytes(ZIP).unwrap();
    let invalid = r#"{"Document.title":"staged","Navigator.language":1}"#;
    assert!(plan.fixed_values(invalid).is_err());
    let duplicate = r#"{"Navigator.language":"a","Navigator.langu\u0061ge":"b"}"#;
    assert!(plan.fixed_values(duplicate).is_err());
    assert!(
        plan.fixed_values(r#"{"Navigator.language":"a","Navigator.languages":[1]}"#)
            .is_err()
    );
    assert!(
        plan.fixed_values(r#"{"Navigator.language":"a","Navigator.languages":["a","b"]}"#)
            .is_ok()
    );
    assert!(
        plan.fixed_values(r#"{"Window.navigator":"blocked"}"#)
            .is_err()
    );
    assert!(
        plan.extension_id("method", "Document.createElement")
            .is_err()
    );
    assert!(plan.extension_id("method", "Document.execCommand").is_ok());
}

fn name(plan: &ResolvedPlan, offset: u32) -> &str {
    let tail = &plan.strings[offset as usize..];
    std::str::from_utf8(&tail[..tail.iter().position(|byte| *byte == 0).unwrap()]).unwrap()
}

#[test]
fn both_realms_restore_the_full_chrome_probe() -> Result<()> {
    let package = IdlPackage::from_bytes(ZIP)?;
    let raw = package.exposure()?.observations(&package)?;
    // Canonical Chrome 154 probe JSON, before removing any descriptors or global_order.
    let expected = [
        "1bcd54430c22b412c8874d12e50786f871e3536eef4c9afd55473b42321aa49e",
        "72a8decc066bc08f4895f795f667cbf27e8db2b2e2386ec829f812c15ec9015e",
    ];
    assert_eq!(raw.as_array().unwrap().len(), expected.len());
    for (i, digest) in expected.iter().enumerate() {
        assert_eq!(
            &format!("{:x}", Sha256::digest(serde_json::to_vec(&raw[i])?)),
            digest
        );
    }
    let mut invalid: serde_json::Value = serde_json::from_slice(&archive::entries(ZIP)?[2])?;
    invalid["bindings"]["realms"][1]["interfaces"]["Event"]["prototype"][0] =
        "unknownMember".into();
    let env = Exposure::parse(&serde_json::to_vec(&invalid)?)?;
    assert!(
        linker::build(&package, &env)
            .unwrap_err()
            .to_string()
            .contains("unknown reference")
    );
    Ok(())
}
