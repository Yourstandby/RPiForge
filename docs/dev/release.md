# 打包与内核升级

## 打包

```bash
sh scripts/package.sh --build    # 前端 → 壳（release）→ 内核（release）→ dist/RPiForge-win64/ + zip
sh scripts/package.sh            # 用已建好的产物，只重打包
```

包内容：

| 文件 | 说明 |
| --- | --- |
| `rpiforge-shell.exe` | Tauri 壳，前端产物在构建时内嵌（改前端要重编壳） |
| `rpi.exe` | pi-rust 内核，零改动 |
| `RPiForge.ico` / `LICENSE-core.txt` | 图标 / 内核许可证 |

自检（都不开窗口）：壳体积 > 3MB（证明内嵌了前端，没退回「去连 dev server」）、
包内 `rpi.exe` 与壳同目录。

运行时依赖：Windows 10/11 自带 WebView2 Runtime；老系统需先装。

## 还缺的（诚实清单）

- 没有 NSIS/msi 安装器（现在只有 zip 解压即用）
- 没有代码签名
- 没有自动更新检查（要做就做「查 GitHub Releases → 提示 → 用户手动下载」，
  **不做静默更新**）

## 内核升级演练

```bash
sh scripts/upgrade-core.sh <tag>    # 移 submodule 指针 → 跑契约校验 → 失败自动退回
sh scripts/check-core.sh            # 只校验零改动与基线
```

校验内容：submodule 是否干净、指针是否等于记录的 tag、`rpi --mode rpc` 的 ready 帧是否
仍带壳依赖的命令、协议基线（`PI_BASELINE`）是否变化。
