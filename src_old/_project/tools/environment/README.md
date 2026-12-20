# 环境采集与验证

[离线 IDL 工具](../idl/README.md) 生成两文件定义包，无需启动浏览器。已有仓库运行包时，构建 wheel 无需重新采集。

在仓库根目录运行，Chrome 必须与定义版本完全一致。输出使用独立路径：

```powershell
python -m tools.environment.capture --chrome build/idl154/cft/chrome-win64/chrome.exe --idl build/definitions.zip --runtime build/runtime.zip --output build/environment.json
python -m tools.environment.verify
python -m tools.environment.compare --chrome build/idl154/cft/chrome-win64/chrome.exe --idl build/runtime.zip --environment build/environment.json --python build/visit315/Scripts/python.exe --output build/compare
```

采集器将 Window 和 DedicatedWorker 的接口顺序及描述符差异写入运行包的 `exposure.json`。普通 JSON 仅含 navigator、device、locale、viewport、screen；Profile 也可只覆盖其中部分字段。`verify` 检查仓库 `idls/` 和 `envs/` 是否成对，核对定义、版本与默认 UA，并由 Rust 链接。`compare` 验证 Window 反射结果，不代表所有成员的行为已经实现。
