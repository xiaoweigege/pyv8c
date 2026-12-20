# IDL 离线工具

**E3 归档规则**：离线 `tools.idl.build` 生成 manifest.json 和 definitions.json，无需 Chrome。用 `python -m tools.environment.capture --chrome <同版chrome.exe> --idl <定义.zip> --runtime <运行.zip> --output <环境.json>` 生成含 exposure.json 的运行包和独立的普通环境。Browser 只加载运行包，按 ZIP 内容缓存计划；环境覆盖不参与链接。切换版本时显式传入对应环境以匹配 UA。


[schema.py](schema.py) 校验当前 v2 提取快照。[model.py](model.py) 定义离线编译器的标准模型，正式 ZIP 只接受标准化定义 v3；提取快照不是归档格式。

日常构建从 [idls/](../../idls/) 读取已有定义包，默认版本见 [default.txt](../../idls/default.txt)。[envs/](../../envs/) 保存独立环境。两者随 wheel 分发，使用已有归档无需 Chromium、Chrome 或 Playwright。

## 生成定义包

在仓库根目录执行。只需要 Chromium 源码与生成绑定，当前基线为 154.0.8030.0。

```powershell
python -m tools.idl.build
```

可指定 `--chromium-root`、`--chromium-out`、`--work-dir`、`--output`。加 `--check` 会重新提取并比较 ZIP，不覆盖归档。

切换来源时显式传入 `--chromium-version`、`--v8-version`、`--chromium-root`、`--chromium-out`，版本必须分别匹配源码 `chrome/VERSION` 和 `v8/include/v8-version.h`。后者并非运行时 V8 版本。未指定输出时写入 `idls/<Chromium 版本>.zip`，非默认版本使用独立工作目录。生成后用[同版 Chrome 采集环境](../environment/README.md)。

### 从原生 Ninja 生成目录提取 145

`--chromium-root` 必须指向匹配版本的源码（至少包含 `chrome/VERSION`、V8 版本头、Blink Web IDL 读取器及其 Python 依赖）。本机 154 源码树旁的 `out/Bindings` 是独立的 145 产物，因此这里使用已从 145 标签导出的读取器目录。其他机器请换成自己的 145 源码路径。

```powershell
python -m tools.idl.build --chromium-version 145.0.7632.162 --v8-version 14.5.201.17 `
    --chromium-root build/idl145/src --chromium-out D:/src/chromium/src/out/Bindings `
    --work-dir build/idl145/direct --check
```

首次生成时去掉 `--check`。直接读取 `gen/third_party/blink/renderer/bindings/web_idl_database.pickle`，用 `build.ninja` 的 Cronet 版本核对来源，从 `toolchain.ninja` 的 core、modules 及两组测试输入还原清单。原始 Ninja 目录只读。145 的 indexed handler 缺少两个可选回调，按未安装处理。归档后运行 `python -m tools.environment.capture --idl idls/145.0.7632.162.zip --chrome build/idl145/cft/chrome-win64/chrome.exe`。

### 154 分步提取

分步命令如下。已有提取快照时从 compile 开始。

```powershell
$src = "D:/src/chromium/src"
$out = "$src/out/Idl154Fresh"
$work = "build/idl154"

python -m tools.idl.extract --chromium-root $src `
    --web-idl-database "$out/web_idl_database.pickle" `
    --bindings-dir "$out/gen/third_party/blink/renderer/bindings" `
    --source-manifest "$out/source-manifest.json" --output "$work/schema-v2.json"

python -m tools.idl.compile --idl "$work/schema-v2.json" `
    --bindings-dir "$out/gen/third_party/blink/renderer/bindings" --output-dir "$work/normalized"
python -m tools.idl.package --input-dir "$work/normalized" --output idls/154.0.8030.0.zip
```

## 离线编译与对照

`normalized/definitions.json` 是正式定义。`normalized/audit.json` 保存证据位置和摘要，打包时校验，不随 ZIP 分发。`--check` 验证整个流程可复现。更新定义后需重新采集配对环境。

```powershell
python -m tools.idl.build --check
python -m tools.idl.audit --idl build/idl154/schema-v2.json --archive idls/154.0.8030.0.zip --output build/idl154/static-audit.json
cargo test --locked -p pyv8c-idl
```

## 环境与绑定

环境由[环境工具](../environment/README.md)单独采集。Rust 在 Browser 创建时读取 ZIP 与环境 JSON，解析并共享只读绑定计划。运行 `python -m tools.environment.verify` 可离线检查所有配对归档，需安装 Rust 工具链。详见[数据包说明](../../docs/IDL.md)。

静态审计使用 Cargo 从 [Rust 登记](../../src/rust/idl/registry/mod.rs) 导出能力表。省略归档时只检查声明和分派；提供包含曝光表的运行包时，`unused_window_bindings` 列出该版 Window 未暴露的登记，`unassigned_operations` 列出未分配的回调号名称。单独查看登记可运行 `cargo run --locked --quiet -p pyv8c-idl --example bindings`。
