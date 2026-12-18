# 番茄阅读器

<p align="center">
  <img src="assets/readme/hero.png" alt="番茄阅读器：WINDOWS 桌面客户端，单个 exe 免安装，11.7 MB，Windows 10 / 11" width="900">
</p>

番茄小说的 **Windows 桌面客户端**。单个 exe，双击即用——**小说（含听书）· 短剧 · 漫剧 · 漫画**，一个客户端全都要。

- **11.7 MB**，零运行时依赖（系统自带 WebView2，不用装任何东西）
- **不安装、不注册、不写注册表**；删掉数据目录就是完全卸载
- 业务核心与 Android 版**同源**：同一个 `fqapi_core`，同一条签名 / 设备池 / CENC 解密 / 选流链路，不是另写一套

---

## 项目来源与致谢

本项目站在以下两个开源项目的肩膀上，在此致以诚挚感谢：

- **[vdnight89/tomato-supermarket](https://github.com/vdnight89/tomato-supermarket)** —— 本桌面客户端的直接上游。Tauri v2 外壳、loopback 同源启动、资源内嵌、单文件免安装的架构，以及发现 / 搜索 / 详情 / 书架 / 设置等界面，均在其基础上修改而来。
- **[POf-L/Fanqie-novel-Downloader](https://github.com/POf-L/Fanqie-novel-Downloader)** —— `core/` 中 `fqapi_core` 业务的来源。签名算法、设备池轮换、CENC 解密、短剧选流、漫画图片解密等协议实现来自这个项目（其内部代号 `fqapp`，Android 应用 ID `com.pofl.fanqienoveldownloader`）。

本项目在两者之上做了独立演进：更名、桌面端排版与自定义字体、本地电子书导入（TXT / MD / HTML / EPUB）、多格式导出（TXT / EPUB / HTML / Markdown）等。两个上游项目按各自的 GPL 许可证开源，本项目沿用其 `LICENSE`。

---

## 真实界面

下面每一张都是本机实机截图，未经修饰。

<table>
<tr>
<td width="50%" valign="top"><img src="assets/readme/screens/01-discover-dark.webp" alt="发现页：继续阅读、频道标签与排行榜" width="100%"><br><sub><b>发现</b>——继续阅读、频道切换、排行榜</sub></td>
<td width="50%" valign="top"><img src="assets/readme/screens/02-drama-channel.webp" alt="短剧与漫剧频道：竖屏短剧封面墙" width="100%"><br><sub><b>短剧 / 漫剧</b>——竖屏封面墙，选流后直接播放</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/readme/screens/03-detail.webp" alt="作品详情页：简介、标签、开始观看与章节目录" width="100%"><br><sub><b>详情</b>——简介、标签、开始观看 / 下载、章节目录</sub></td>
<td width="50%" valign="top"><img src="assets/readme/screens/04-drama-player.webp" alt="短剧播放器：竖屏播放界面" width="100%"><br><sub><b>短剧播放</b>——竖屏沉浸，界面元素默认隐藏</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/readme/screens/06-novel-read.webp" alt="小说阅读页：沉浸式正文与底部工具栏" width="100%"><br><sub><b>小说阅读</b>——沉浸正文，字号 / 行距 / 主题可调</sub></td>
<td width="50%" valign="top"><img src="assets/readme/screens/07-listen.webp" alt="听书页：封面、章节与逐句朗读控制" width="100%"><br><sub><b>听书</b>——逐句朗读，进度跟随章节</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/readme/screens/05-comic.webp" alt="漫画阅读页：整页画面" width="100%"><br><sub><b>漫画</b>——图片解密后本地提供，按章翻页</sub></td>
<td width="50%" valign="top"><img src="assets/readme/screens/08-library.webp" alt="书架页：继续阅读、最近浏览与收藏" width="100%"><br><sub><b>书架</b>——继续阅读 / 最近浏览 / 收藏，本地保存</sub></td>
</tr>
</table>

<p align="center">
  <img src="assets/readme/screens/09-single-file.webp" alt="发布产物：番茄阅读器.exe 与 SHA256SUMS" width="340">
  <br><sub>发布产物：一个 exe + 一份校验和</sub>
</p>

---

## 能做什么

| 功能 | 说明 |
| --- | --- |
| 发现 | 番茄书城推荐流与排行榜，封面、作者、分类直达 |
| 搜索 | 小说 / 漫画 / 短剧三个频道，结果分页与缓存 |
| 详情 | 作品信息、目录分卷展示、前端缓存下载、后端整本打包下载 |
| 小说阅读 | 正文解密渲染、章节跳转、阅读进度 |
| 听书 | 小说的一项功能：从小说详情页或阅读页进入。逐句朗读与进度跟随，可切换 AI 音色或真人讲书；优先使用上游音频流，拿不到时用系统语音合成朗读脚本 |
| 短剧 / 漫剧 | 短剧自播放：走番茄 V5 链路取播放包，客户端内直接播放，支持 360P–1080P 切换（自动过滤不支持的编码，同画质优先 h264） |
| 漫画 | 图片解密后本地提供，按章翻页 |
| 书架 | 继续阅读 / 最近浏览 / 收藏，本地保存，标题懒加载 |
| 设置 | 主题、正文字号、行距、音量、倍速、自动下一章 |

移动端精简版砍掉的短剧、听书、漫剧，这里都补齐了。

**只有内容消费，没有登录与社交写入**——与 Android 版范围一致：没有追剧、点赞、分享等写操作。

### 桌面端重新设计过，不是手机页面放大

- **固定顶栏**：返回在最左，紧接发现 / 搜索 / 书架导航（当前页高亮），右侧依次为全局搜索、主题切换与设置；宽度不足时导航文字自动收成图标
- **沉浸阅读**：无侧栏、无外壳顶栏，阅读、听书、短剧、漫画四页收起全部界面元素，鼠标移到窗口顶部才唤出页面自己的工具栏
- **宽屏网格**：卡片按窗口宽度自动增减列数，而不是把内容塞进固定宽度的窄列
- **悬停反馈**：卡片抬升、封面微缩放、清晰的键盘焦点环

| 快捷键 | 作用 |
| --- | --- |
| `Ctrl + K` / `Ctrl + F` | 聚焦搜索框 |
| `Ctrl + L` | 打开书架 |
| `Ctrl + ,` | 打开设置 |
| `Ctrl + D` | 切换浅色 / 深色 |
| `Alt + ←` / `Alt + →` | 后退 / 前进 |
| `S` | 沉浸页（阅读 / 听书 / 短剧 / 漫画）打开设置面板 |
| `F11` | 全屏 |
| `Esc` | 退出全屏，或唤回沉浸页的界面元素 |

---

## 快速开始

### 1. 下载

从 [Releases v1.0.0](https://github.com/ziwensite/tomatoReader/releases/tag/v1.0.0) 下载 **`tomatoReader-v1.0.0.exe`**（11.4 MB）。

> GitHub 的 Release 资产名不接受非 ASCII 字符，所以下载到的文件名是 `tomatoReader-v1.0.0.exe`。
> 双击运行后，窗口标题和任务栏显示的产品名是 **番茄阅读器**。

### 2. 双击运行

把 exe 复制到任意目录（U 盘、桌面、只读共享都可以），双击即可。**没有安装步骤、没有服务、没有依赖目录。**

首次启动会在 `%LOCALAPPDATA%\tomatoReader` 建立数据目录，之后所有状态（书架、收藏、阅读进度）都在那里。删掉那个目录就等于完全卸载。

### 3. 校验下载

Release 里同时提供 `SHA256SUMS`，其中的文件名与资产名一致：

```powershell
Get-FileHash .\tomatoReader-v1.0.0.exe -Algorithm SHA256
# 与 SHA256SUMS 里的值一致即未被篡改
```

### 系统要求

| 项 | 要求 |
| --- | --- |
| 操作系统 | Windows 10 21H2 / Windows 11（x64） |
| WebView2 运行时 | 系统自带。Win11 与较新的 Win10 已预装；缺失时安装 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) 即可 |
| 网络 | 需要访问番茄公开接口 |

### 便携模式（可选）

默认数据目录在 `%LOCALAPPDATA%`，这样 exe 本身永远只有一个文件。想做成纯 U 盘绿色版：

```powershell
$env:TOMATOREADER_HOME = "E:\tomatoReader-data"
.\番茄阅读器.exe
```

`TOMATOREADER_HOME` 指向的目录会成为唯一的数据落点（含设备池、漫画图片缓存、日志）。

---

## 它是怎么跑起来的

```
番茄阅读器.exe  (单个文件)
├── desktop/        Tauri v2 外壳：窗口、单实例、资源内嵌、loopback 启动
├── core/           fqapi_core：与 Android 版完全一致的 Rust 核心
├── ui/             Web UI：发现 / 搜索 / 详情 / 阅读 / 听书 / 短剧 / 漫画 / 书架 / 设置
└── runtime/        默认配置与响应过滤器（编译进 exe，首次启动释放）
```

启动流程：

1. 外壳把内嵌的 Web UI 与默认配置写进数据目录。UI 每次覆盖（保证升级生效），配置文件只在缺失时创建，不会覆盖用户改动。
2. 启动 Rust 核心，加载配置、设备池与过滤器，监听 loopback 端口。
3. 窗口直接打开 `http://127.0.0.1:<端口>/_session/<一次性能力>`；适配器把它换成 HttpOnly 会话 Cookie 后重定向到 `/`。

浏览器上下文与 API **同源**，因此不需要任何 CORS 例外，页面也永远拿不到会话能力串。loopback 保留了 Host / Origin 校验与会话校验。

### 为什么端口要固定

Web UI 的 origin 是 `http://127.0.0.1:<端口>`。端口一变，浏览器就当作一个全新站点，localStorage 里的书架、收藏、阅读位置全部作废。因此外壳优先使用 `config.json` 的 `port`（8080），被占用时顺延 8 个端口，全都占用才退让给系统随机端口——这时会在日志里明确告警。

---

## 从源码构建

需要 Rust stable（已在 1.99.0 上验证）。Node、Tauri CLI 都不需要。

```powershell
cargo build --release -p tomato-reader
# 产物: target\release\tomato-reader.exe
```

或者用封装脚本，它会顺便产出校验和：

```powershell
.\tools\build.ps1
# 产物: dist\番茄阅读器.exe + dist\SHA256SUMS
```

> 改过 `ui/` 下的文件后必须重新 `cargo build`——UI 是**编译期内嵌**进 exe 的，不是运行时从磁盘读取。

### 校验

```powershell
cargo test --offline -p fqapi_core   # 核心协议与回归测试
.\tools\check-format.ps1              # rustfmt 覆盖检查
```

`fqapi_core` 当前 **194 项通过**。另有 6 项用例需要 Windows 开发者模式（创建符号链接需 `SeCreateSymbolicLinkPrivilege`），未开启时以 `os error 1314` 失败——这是环境限制，不是回归。

---

## 已知限制

- **仅 Windows x64。** 外壳用了 Tauri v2 + WebView2，跨平台需要另行适配。
- **设备池明文存储。** Android 版用 Keystore 里的密钥加密设备池，PC 版没有接入 DPAPI，核心会在日志里提示 `saving device pool unencrypted`。设备身份存放在 `%LOCALAPPDATA%\tomatoReader\config\device_pool.json`，属于本机用户数据。
- **听书优先用上游音频流**，拿不到时才回退系统语音合成朗读带时间戳脚本；回退后的音色取决于系统里安装的中文语音包。
- **部分推荐频道上游可能返回空。** 书城、看剧、漫画频道内容稳定；小说与经典频道是否可用取决于番茄当前的 `tab_type` 配置，页面会提示「这个频道暂时没有内容」而不是转圈。
- **部分短剧上游不提供播放包。** 短剧走番茄 V5 链路（`video_tab/multi_video_model`）取播放包，多数剧集可正常播放；但个别剧目上游对全部剧集稳定返回 `PACK_SERVICE_ERROR`（旧 `video_model/v1` 门同样回空），此时页面会如实提示「上游返回 v5=服务异常」而不是笼统地说没有流。这是内容侧的可用性差异，与签名、设备、ID 映射无关。
- **非漫画章节的漫画正文不可读。** 用小说 id 请求漫画正文时，上游返回 `content="Invalid"` 与 `crypt_status=2`，这不是密文而是「无漫画内容」的哨兵值；页面会提示「该章节没有可阅读的漫画内容（上游 crypt_status=2）：可能不是漫画章节」，而不是报解密错误。搜索结果已按类别分流（见下一条），此提示只会在书架或历史里残留的小说 id 打开漫画页时出现。
- **搜索结果不再跨类复制。** 上游某个频道搜索为空时，番茄网关会把「综合」结果复制过去。桌面端已从源头收紧：只有 书籍/听书 允许回退复制，漫画与短剧 tab 保持为空并显示「没有找到相关结果」，避免把小说误标成漫画后触发上一条的错误。
- **仅内容消费，不提供登录与社交写入。** 与 Android 版范围一致。

---

## 许可

沿用上游项目 [vdnight89/tomato-supermarket](https://github.com/vdnight89/tomato-supermarket) 与 [POf-L/Fanqie-novel-Downloader](https://github.com/POf-L/Fanqie-novel-Downloader) 的 GPL-3.0 `LICENSE`，详见仓库根目录的 `LICENSE` 文件。
