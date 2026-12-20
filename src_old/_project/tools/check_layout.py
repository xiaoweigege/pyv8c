"""不依赖 V8 SDK 的工程布局检查，供源码 CI 与本地验收共用。"""

import ast
import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def check_native_boundaries():
    core = ROOT / "src/rust/core/src"
    # 领域模块可相互协作，但不能向上调用 ABI、调度器、V8 或 Python。
    forbidden = re.compile(r"\b(?:abi|runtime|pyo3|v8)\s*::|\b(?:extern\s+\"C\"|pyv8c_\w+)")
    for name in ("dom", "loading", "navigation", "events"):
        folder = core / name
        assert (folder / "mod.rs").is_file(), folder
        for path in folder.rglob("*.rs"):
            source = re.sub(r"//.*", "", path.read_text(encoding="utf-8"))
            assert not forbidden.search(source), path
            # DOM owns the tree. Loading consumes DOM and receives navigation inputs.
            if name in {"dom", "loading"}:
                upstream = "loading" if name == "dom" else "navigation"
                assert not re.search(
                    rf"\b{upstream}\s*::|\b(?:crate|super)::\s*{upstream}\b", source
                ), path
    for name in ("browser.rs", "fetch.rs"):
        assert not forbidden.search(
            re.sub(r"//.*", "", (core / name).read_text(encoding="utf-8"))
        ), name
    # Only the SDK client may link the Python adapter to the native runtime.
    allowed = {"pyv8c": {"host-client"}, "host-client": set(), "core": {"idl"}, "idl": set()}
    for name, dependencies in allowed.items():
        manifest = core.parents[1] / name / "Cargo.toml"
        config = tomllib.loads(manifest.read_text(encoding="utf-8"))
        for key, spec in config.get("dependencies", {}).items():
            if isinstance(spec, dict) and "path" in spec:
                assert (manifest.parent / spec["path"]).resolve() in {
                    core.parents[1] / dep for dep in dependencies
                }, (manifest, key)
            assert name == "pyv8c" or not key.startswith("pyo3"), (manifest, key)
    sdk = (ROOT / "src/abi/host_abi.h").read_text(encoding="utf-8")
    assert not (ROOT / "src/cpp/host").exists(), "Host control belongs to Rust"
    declarations = set(re.findall(r"\b(nr_\w+)\s*\(", sdk))
    rust_abi = ROOT / "src/rust/core/src/abi"
    definitions = {
        name
        for source in rust_abi.rglob("*.rs")
        for name in re.findall(r'extern "C" fn (nr_\w+)\(', source.read_text(encoding="utf-8"))
    }
    assert declarations == definitions, declarations ^ definitions
    assert not re.search(r'^\s*#include\s+"', sdk, re.M), "SDK must not import engine headers"
    for path in (ROOT / "src/cpp/idl").rglob("*"):
        if path.suffix in {".h", ".cpp"}:
            includes = re.findall(
                r'^\s*#include\s+"([^"]+)"', path.read_text(encoding="utf-8"), re.M
            )
            for item in includes:
                if item.startswith("web/"):
                    assert item in {"web/bindings/adapters.h", "web/bindings/conversions.h"}, path
            assert not any(item.startswith("host/") for item in includes), path


def check_abi_versions():
    pairs = {
        "runtime": ("runtime_abi.h", "runtime.rs", "kRuntimeAbiVersion", "RUNTIME_ABI_VERSION"),
        "agent": ("agent_abi.h", "agents.rs", "kAgentAbiVersion", "AGENT_ABI_VERSION"),
        "dom": ("dom_abi.h", "dom.rs", "kDomAbiVersion", "DOM_ABI_VERSION"),
        "host_action": (
            "host_action_abi.h",
            "host_actions.rs",
            "kHostActionAbiVersion",
            "HOST_ACTION_ABI_VERSION",
        ),
        "scheduler": (
            "scheduler_abi.h",
            "scheduler.rs",
            "kSchedulerAbiVersion",
            "SCHEDULER_ABI_VERSION",
        ),
        "execution": (
            "execution_abi.h",
            "execution.rs",
            "kExecutionAbiVersion",
            "EXECUTION_ABI_VERSION",
        ),
        "resource": (
            "resource_abi.h",
            "resources.rs",
            "kResourceAbiVersion",
            "RESOURCE_ABI_VERSION",
        ),
        "host": ("host_abi.h", "sdk/mod.rs", "kHostAbiVersion", "HOST_ABI_VERSION"),
    }
    headers = ROOT / "src/abi"
    rust = ROOT / "src/rust/core/src/abi"
    for name, (header_name, rust_name, cpp_constant, rust_constant) in pairs.items():
        header_text = (headers / header_name).read_text(encoding="utf-8")
        rust_path = rust / rust_name
        rust_text = rust_path.read_text(encoding="utf-8")
        header_match = re.search(rf"\b{cpp_constant}\s*=\s*(\d+)\s*;", header_text)
        rust_match = re.search(rf"\b{rust_constant}:\s*u32\s*=\s*(\d+)\s*;", rust_text)
        assert header_match and rust_match, f"missing {name} ABI version declaration"
        assert header_match.group(1) == rust_match.group(1), (
            f"{name} ABI version differs: C++={header_match.group(1)}, Rust={rust_match.group(1)}"
        )
    for path in headers.glob("*_abi.h"):
        text = path.read_text(encoding="utf-8")
        match = re.search(r"\b(k\w+AbiVersion)\s*=\s*(\d+)\s*;", text)
        if match:
            if match.group(1) == "kHostAbiVersion":
                continue  # Checked against the Host DLL's nr_host_abi_version export above.
            assert re.search(
                rf"static_assert\(\s*{match.group(1)}\s*==\s*{match.group(2)}\s*\)",
                text,
            ), f"{path.name} must lock its ABI version in a static assertion"


def main():
    check_native_boundaries()
    check_abi_versions()
    config = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    package = config["project"]["name"]
    build = config["tool"]["maturin"]
    assert package == "pyv8c" and build["module-name"] == "pyv8c._pyv8c"
    manifest = ROOT / build["manifest-path"]
    assert manifest == ROOT / "src/rust/pyv8c/Cargo.toml"
    assert tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]["name"] == "pyv8c-python"
    assert build["python-source"] == "src"
    for path in ("src/abi/host_abi.h", "src/rust/core/src/abi/sdk/mod.rs"):
        assert (ROOT / path).is_file(), path
    source = ROOT / build["python-source"] / package
    for name in ("__init__.py", "_pyv8c.pyi", "py.typed"):
        assert (source / name).is_file(), name
    for folder in (source, ROOT / "tests/python"):
        for path in folder.glob("*.py"):
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.ImportFrom):
                    imports = [node.module or ""]
                elif isinstance(node, ast.Import):
                    imports = [item.name for item in node.names]
                else:
                    continue
                assert all(
                    name.split(".")[0] not in {"legacy", "pyv8c_runtime"} for name in imports
                ), path

    for folder in (ROOT, ROOT / "refactoring-plan", ROOT / "docs"):
        for path in folder.glob("*.md"):
            text = path.read_text(encoding="utf-8")
            assert text.count("```") % 2 == 0, path
            for target in re.findall(r"\]\(([^)]+)\)", text):
                if "://" in target or target.startswith("#"):
                    continue
                assert (path.parent / target.split("#")[0]).exists(), (path, target)
    print("pyv8c layout verified")


if __name__ == "__main__":
    main()
