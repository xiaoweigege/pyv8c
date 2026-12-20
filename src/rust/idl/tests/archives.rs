use pyv8c_idl::{IdlPackage, definition::Site, exposure::Shape};
use std::path::Path;

#[test]
fn both_releases_preserve_reflection_and_callable_signatures() -> anyhow::Result<()> {
    let archives = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../idls");
    for (version, window, worker) in [("145.0.7632.162", 896, 256), ("154.0.8030.0", 917, 271)] {
        let package = IdlPackage::load(archives.join(format!("{version}.zip")))?;
        assert_eq!(package.chromium_version(), version);
        let definitions = package.definitions()?;
        assert_eq!(
            definitions["Window"].parent.as_deref(),
            Some("WindowProperties")
        );
        for (name, base, factory, dictionary) in [
            ("DOMRect", "DOMRectReadOnly", "fromRect", "DOMRectInit"),
            ("DOMPoint", "DOMPointReadOnly", "fromPoint", "DOMPointInit"),
        ] {
            let d = definitions[name];
            assert_eq!(d.parent.as_deref(), Some(base));
            let constructor = &d.constructors[0];
            assert_eq!(constructor.required_arguments, 0);
            assert_eq!(constructor.arguments.len(), 4);
            let operation = d
                .members
                .iter()
                .find(|m| m.name == factory && m.is_static)
                .unwrap();
            let input = &operation.overloads[0].arguments[0];
            assert_eq!(input.ty.name.as_deref(), Some(dictionary));
            assert_eq!(input.default.as_deref(), Some("{}"));
            let fields = &package.dictionary(dictionary).unwrap().members;
            assert_eq!(fields.len(), 4);
            assert!(
                fields
                    .iter()
                    .all(|f| f.ty.name.as_deref() == Some("unrestricted double"))
            );
        }
        let exposure = package.exposure()?;
        let realms = exposure.realms(&package)?;
        assert_eq!(realms.len(), 2);
        for realm in realms {
            let root = realm.root()?;
            assert_eq!(
                realm.interfaces.len(),
                if root == "Window" { window } else { worker }
            );
            for (name, surface) in &realm.interfaces {
                let props = surface.link(&definitions, name, root)?;
                if name == "DOMRect" {
                    let rows = &props.sites[Site::Prototype as usize];
                    assert_eq!(
                        rows.iter().map(|r| r.key).collect::<Vec<_>>(),
                        [
                            "x",
                            "y",
                            "width",
                            "height",
                            "constructor",
                            "Symbol(Symbol.toStringTag)"
                        ]
                    );
                    assert_eq!(rows[0].desc.shape, Shape::Accessor(true, true));
                }
                if name == "Response" {
                    for (site, argc) in [(Site::Interface, 1), (Site::Prototype, 0)] {
                        let row = props.sites[site as usize]
                            .iter()
                            .find(|r| r.key == "json")
                            .unwrap();
                        let member =
                            &definitions["Response"].members[row.property.unwrap().member.unwrap()];
                        assert_eq!(member.is_static, site == Site::Interface);
                        assert_eq!(member.overloads[0].required_arguments, argc);
                    }
                }
            }
        }
    }
    Ok(())
}
