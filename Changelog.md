## v2.5.18

- 内核升级至 `v1.19.32-app-dns-12`：合入上游 `CVE-2026-97031` TLS 安全修复、SOCKS 域名与整数范围溢出校验、DoH 拨号超时防堆积、切换网络清理在途 DNS 查询、域名匹配统一小写、亚毫秒测速修正、xhttp 时钟异常防崩溃及 Go 1.27/1.28 TFO 兼容。
- 降低后台常驻与前端热路径资源占用：限制 Tokio worker 线程上限、优化托盘网速与菜单批量更新、窗口隐藏时暂停日志订阅并减少流量/连接/代理重复分配。
- 修复配置、订阅与平台细节：补齐备份恢复写锁与异步解压、修复未加引号的 REALITY `short-id` 解析、支持订阅用量小数与 8 MiB 响应上限、保护扩展脚本配置顺序与安全整数、单实例唤醒绕过系统代理，以及 Windows 默认绕过 `*.local` 与托盘跳过 Win 键快捷键。

## v2.5.17

- 修复 macOS TUN 模式下 `DIRECT` UDP 短连接端口碰撞引发的单核满载与流量自环问题（内核升级至 `v1.19.32-app-dns-11`，同步上游 mihomo PR #3616）。
- 日志与连接页精简 `ApplicationProcess` 规则内容展示。
- Windows 安装包升级时提示退出正在运行的应用并重装系统服务。

## v2.5.16

- 全订阅节点体检新增可选免费 Gemini API 地区实测（0 费用 `countTokens`）与新手创建引导，默认按 IPv4 目标对齐 App Proxy 真实出站方式，并在地区受限时自动补测域名路径作对照。
- Google 检测改用无 Cookie、禁跳转的 `www.google.com` 首跳 `pref=hkredirect`（IPv4 优先 + 域名对照），与 Gemini API 独立展示；体检支持切 Tab 后台持续运行并记住子 Tab。
- 修复欧洲等地区 YouTube GDPR 同意页误报、欧盟节点 Gemini 网页误杀、TikTok 内部分区码误拼国旗、GCP/CF 入口识别与 AI/媒体受限中文原因展示。

## v2.5.15

- 全订阅节点体检支持入口识别、原生测速、出口分流对照与单节点补测。
- 改进 Windows 物理网络隔离、跨平台地区显示和选点后的首页刷新。

## v2.5.14

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- 修复 Netflix 目录检测将测速服务可达误报为非自制片可见的问题。
- Bundle patched core `v1.19.32-app-dns-10`: exclude active TUN DNS endpoints before building upstream resolvers and reject policies left empty after filtering.
- Remove implicit half-deadline system DNS fallback on enabled subscription profiles so slow public DoH lookups honor the full deadline without falling back to polluted local answers.
- Resolve `DIRECT` leaf exits with the profile's `direct-nameserver` and skip final lookups for `REJECT`/`REJECT-DROP` exits.
- Propagate the application DNS context to subsequent destinations sent on the same UDP socket.

**🍎 macOS**

- macOS: parse native resolvers per record, exclude Clash-owned `ClashVergeTunDNS-*` endpoints while preserving Wi-Fi/VPN split DNS, route explicit native upstreams via `DIRECT`, and refresh native DNS on network changes.

</details>



<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- Default App TUN public DoH presets to `#RULES` so application DNS follows each app's bound exit, and clarify `#RULES` vs pinned node/group behavior in the DNS editor.

</details>

## v2.5.13

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- Preserve existing accounts and configuration during upgrades and recover missing cached files.
- Synchronize the service’s core with the installed application before startup.
- Fix application update checks rejecting the release metadata.

**🍎 macOS**

- macOS: refresh the installed application’s launch entry after replacement.
- macOS: wait for the old service to stop before repairing it during upgrades.

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- Store account passwords and sessions in private local files.
- Update the application from this project’s signed GitHub Releases.
- Use only the bundled patched core and remove separate core upgrades.

</details>

## v2.5.12

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- Remove missing applications and their saved routing settings when refreshing the application list.
- Keep application DNS on its selected exit across global and shared subscriptions, while disabled apps retain native networking.
- Preserve cached application addresses across core restarts and routing changes.
- Resolve IPv6-only domains when IPv4 answers are empty.
- Accept legacy subscription DNS selectors while preserving explicitly named nodes.
- Stop warning about canceled DNS requests after another upstream replies successfully.

**🖥️ Windows**

- Windows: route native application traffic correctly when network route metrics differ.

**🍎 macOS**

- macOS: keep DNS queries inside TUN and remove the temporary resolver when TUN stops.

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- Update project documentation and help links for Clash Verge App Proxy.

</details>

## v2.5.11

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- Fix app-only TUN routing so disabled apps keep system DNS and routes, and enabled apps try subscription DNS before system DNS.
- Preserve network adapter DNS when starting, reloading, or stopping TUN.

</details>

## v2.5.10

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- Add global and per-subscription DNS overrides that follow each application's selected subscription.
- Add a button to load the bundled core after upgrading application routing features.

</details>

## v2.5.9

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- Fix Freecat account sign-in on fresh installations without importing a Core file.

</details>

## v2.5.8

<details>
<summary><strong> 🐞 修复问题 </strong></summary>

- Fix the first saved subscription remaining inactive until it is applied again.
- 修复系统托盘代理组行不显示延迟、超时项与未测过项无法区分的问题
- 修复不同订阅源的同名节点测速和延迟显示指向错误节点的问题
- 修复端口设置混淆保存值与运行值、输入无效时缺少提示的问题
- 修复已有内核进程阻止启动时缺少多语言说明和处理建议的问题
- 修复从开始菜单再次打开应用后，窗口反复弹出并提示启动失败的问题
- 修复多个代理集合包含同名节点时，代理组中的节点变灰并显示 ambiguous、无法选择的问题
- 修复手动更新时重复下载后台已下载的安装包、启动时选「稍后」后每次启动都重新下载的问题
- 修复下载更新时镜像缓慢或卡住不会切换下载地址、点击「取消」无法中止下载的问题
- 修复关闭「自动检查更新」后，启动时仍弹出已下载更新的安装提示的问题
- 修复从 Dock 退出、注销或关机时，应用可能长时间卡住无法退出的问题
- 修复宽窗口下「订阅」页每行显示过多卡片，导致配置名称被截断的问题

**🖥️ Windows**

- 修复 Windows 升级后因文件权限异常无法启动、需要手动清理配置的问题
- 修复 Windows 服务启动类型被改为手动后，软件启动卡住约两分钟的问题，并提供一键修复
- 修复 Windows 长时间运行后，托盘菜单点击无响应的问题

**🍎 macOS**

- 修复 macOS 关闭 TUN 或退出后，系统 DNS 仍停留在 `114.114.114.114` 导致无法解析域名的问题

**🖥️/🍎 Windows/macOS**

- 修复 Windows/macOS 打开系统托盘菜单时，节点延迟与自动选择状态未刷新的问题

</details>

<details>
<summary><strong> ✨ 新增功能 </strong></summary>

- 新增系统托盘代理组中的「测试延迟」菜单项
- 新增「应用代理」页面，支持指定应用代理开关、未指定应用沿用全局配置、查看应用连接及节点延迟，支持按应用选择规则分流或强制代理，支持独立订阅来源和节点

**🖥️ Windows**

- Add Windows application routing with app discovery, process inheritance and temporary process settings
- Add Windows Freecat account subscriptions with sign-in and encrypted updates

**🍎 macOS**

- Add macOS Freecat account subscriptions with sign-in, encrypted subscription updates and Keychain credential storage

</details>

<details>
<summary><strong> 🚀 优化改进 </strong></summary>

- 优化端口设置窗口的实现，精简重复代码
- 优化侧边栏流量图表的 CPU 占用

**🖥️ Windows**

- 优化 Windows 服务安全检查未通过时的提示：启动、安装或修复服务时说明原因与内核占用，并提供处理方法

</details>
