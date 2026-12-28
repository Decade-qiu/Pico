# Pico 系统资源监控与菜单栏设计方案

**需求来源** [GitHub Issue #3](https://github.com/Decade-qiu/Pico/issues/3) · **代码基线** `accd582` · **调研日期** 2026-12-27 · **状态** 初版设计归档

> [!IMPORTANT]
> 本文保留开发前的调研、备选方案与验收设想。当前行为见[系统资源监控使用与验证](SYSTEM_MONITOR_SUPPORT.md)，实现结构见[架构说明](ARCHITECTURE.md#window-tray-and-background-work)。
>
> 实现与初稿的主要差异如下。
> - 窗口隐藏后，整机 CPU、内存和网卡按菜单栏刷新间隔采样，全部指标关闭时每 5 秒采一次，保留最近 5 分钟的趋势。系统卷每 5 分钟采一次，温度仅在菜单栏启用该指标时采集选定来源。第 5、7 节中的零采样目标已被这一策略取代，文中的性能预算仅为初期目标。
> - 进程列表需手动开始，可搜索、排序。切换页面、隐藏或最小化窗口会立即停采并收起列表。只有面板仍可见且窗口失焦时，已启动的进程采样才有 1 分钟宽限。系统资源页只展示本机接口计数器。菜单栏网速可以选择 Mihomo。
> - macOS 菜单栏采用数值在上、标签在下的固定宽度列，图标可选。当前配置与帧结构分别见 [settings.rs](../src-tauri/src/system_monitor/settings.rs) 和 [types.ts](../src/ipc/types.ts)。

## 初版方案

建议把「系统资源」做成一个在 Mihomo 离线时也能使用的本机面板。首版交付 CPU、内存、进程排行、分接口网络、系统热状态和可排序的菜单栏数值。第二阶段交付经过机型验证的温度、风扇、菜单栏双行与图形样式。磁盘、电池和轻量弹窗按需扩展。

最重要的设计决定是让 Rust 根据**当前页面和菜单栏实际需要的指标**安排采样。主窗口隐藏且菜单栏未启用系统指标时，系统监控不应产生周期性工作。保留原有 Mihomo 采集、统计和暂停逻辑，系统样本只在内存中短暂保存。

[功能与交互](#1-功能与交互) · [现状与实测](#2-现状与实测) · [数据获取与计算](#3-数据获取与计算) · [平台支持](#4-平台支持) · [采集与通信](#5-采集与通信) · [菜单栏与设置](#6-菜单栏与设置) · [开发与验收](#7-开发与验收)

## 1. 功能与交互

Issue 提出了独立面板、菜单栏、低开销和跨平台要求。下表的交付顺序、默认值、时间窗口和具体交互均为建议。标记「增强」的核心需求仍属于 Issue 范围，尤其是温度与风扇。

| 模块 | 用户能看到或操作的内容 | 交付建议 |
| --- | --- | --- |
| 导航 | 侧边栏「系统资源」、命令面板、快捷键 `⌘5`、托盘菜单「打开系统资源」 | 首版 |
| CPU | 整机使用率，用户、系统、空闲分布，60 秒或 5 分钟趋势，逐逻辑核负载条。能确认映射时区分性能核与能效核 | 首版 |
| 内存 | 已用 / 总量、使用率、App 估算、联动内存（Wired）、压缩内存、文件缓存估算、Swap、系统内存压力 | 首版 |
| 进程 | 按 CPU 或内存切换前 5 名，显示名称、占用、计量口径和采样时间。名单覆盖能读取的本机进程，包括没有网络活动的进程 | 首版 |
| 网络 | Wi-Fi、以太网、虚拟接口的状态、上下行速率、累计收发。可选单个接口或物理接口合计，与 Mihomo 观测值并排查看 | 首版 |
| 热状态 | 正常、略高、较高、严重四档，文字配合颜色。无可用温度探头时仍可单独展示 | 首版 |
| 温度与风扇 | CPU、GPU、SSD、电池温度，风扇逐个显示 RPM。标注传感器来源、汇总方式、更新时间 | 增强，按机型启用 |
| 菜单栏基础 | 网络、CPU、内存分别勾选、排序。网速可选来源和主方向，内存可选百分比或已用 GB。纯数值或图标加数值，1 / 2 / 3 / 5 秒刷新 | 首版 |
| 菜单栏增强 | 双行上下行、CPU 迷你柱或负载条、选定的温度读数（°C）、点击指标直达对应区块 | 增强 |
| 设置与隐私 | 通用设置增加「菜单栏与监控」，提供预览、恢复默认、能力说明和持久化。中英文、明暗主题、隐私模式同步 | 首版，跟随各指标交付 |
| 存储与供电 | 卷容量与可用空间、设备读写速率、电量、供电与充放电状态、健康度、循环次数、充放电功率 | Issue 可选 |
| 快捷概览 | 点击展开轻量 Popover，展示已采集摘要。收起后释放额外订阅 | Issue 可选 |

### 面板布局与操作

沿用主窗口默认 1060 × 720、最小 880 × 580 与 52 px 工具栏。宽屏时按下图排列，窄屏按内容区宽度改成两列摘要、单列详情，列表独立横向压缩。布局示意中的数字为模拟值。

```text
系统资源                               最近 1 分钟 / 5 分钟    菜单栏设置
┌ CPU  24% ─────┬ 内存  62% ─────┬ 物理网卡  ↓8.0 MB/s ──┬ 热状态  正常 ┐
└───────────────┴────────────────┴────────────────────────┴──────────────┘
  CPU 趋势与分核                            内存趋势与分项
  用户 16%  系统 8%  空闲 76%               已用 / 总量 · 压力 · Swap
  进程排行  [CPU] [内存]                    温度与风扇（有可用数据时）
  网络  [物理接口合计 ▾]                    [对照 Mihomo]
  接口与状态        下载       上传          累计接收        累计发送
```

- 选择摘要卡定位到详情。图表悬停显示同一时刻的数据和单位。时间窗只裁剪本次打开页面期间的样本，切换不触发历史查询。
- 选择网卡只改变网络图与摘要。菜单栏来源另行配置。保留「前往实时连接」入口查看 Mihomo 连接，避免将网卡流量按进程名强行归属。
- 首次采样显示「正在采样」，已有合法零值正常显示。暂时读不到时显示 `—` 和原因。缺少整类硬件时隐藏对应区块，设置中说明不可用原因。
- 暂停流量采集只影响 Mihomo 一侧。菜单文案明确为「暂停 Mihomo 采集」。离开系统资源页并关闭菜单栏系统指标即可停止系统采样。
- 首版不引入长期系统资源历史、进程结束操作、风扇控制、特权助手、远端上报或新的网络探测。

## 2. 现状与实测

### 接入 Pico 前要处理的差异

| 已核对的实现 | 设计影响 |
| --- | --- |
| [App.tsx](../src/App.tsx) 和 [CommandPalette.tsx](../src/components/common/CommandPalette.tsx) 已把 `⌘4` 分配给分流审计。`pico://navigate` 只接受部分页面 | 保留 `⌘4`，新增 `system` 和 `⌘5`，共用页面校验列表 |
| [engine.rs](../src-tauri/src/collector/engine.rs) 汇总连接帧的上传、下载增量，同时记录 DIRECT 和代理流量。`coreMemoryBytes` 来自内核快照 | 原网速标为「Mihomo 观测」，不能直接称为代理节点流量。整机内存另取 OS 数据 |
| [tray.rs](../src-tauri/src/macos/tray.rs) 的完整菜单和标题快速更新路径都写标题，现有逻辑优先下载。快路径依赖 Mihomo 帧 | 汇合为一个标题写入点。单独保证系统指标在断连或暂停期间仍可更新 |
| [channels.rs](../src-tauri/src/ipc/channels.rs) 管理波形和连接订阅。`wave_subs` 影响 [WAL 刷写频率](ARCHITECTURE.md) | 系统订阅使用独立集合，保持现有流量波形、连接快照和后台约 30 秒刷写策略 |
| [window.rs](../src-tauri/src/macos/window.rs) 关闭时隐藏窗口。[lib.rs](../src-tauri/src/lib.rs) 的 `--silent` 启动没有主窗口 | 需要原生可见性保护，首次从菜单跳转要处理前端尚未监听事件的情况 |
| [config.rs](../src-tauri/src/config.rs) 默认关闭 `showTraySpeed`，反序列化整个配置失败会走首次启动路径 | 新字段必须向后兼容，单个监控选项损坏不能导致原有连接信息丢失 |

### 在一台 Apple Silicon Mac 上做的只读验证

本次用临时原生程序直接调用系统 API，另以只读方式核对 CPU 拓扑。只查询探针自身的进程用量。没有启动 Pico、连接控制器或读取生产数据库。下表反映接口可用性，完整产品的精度、能耗和多机型覆盖仍需验收。

| 检查 | 实际结果 | 对实现的约束 |
| --- | --- | --- |
| CPU | 两次总量读取间隔约 1 秒，tick 总增量为正。分核返回长度符合逻辑核数 × 4 | 首帧只建立基线，分核只在需要时采集 |
| 核心映射 | 本机 `perflevel0` 是性能核，设备树中最小逻辑编号却属于能效核 | 禁止按 `perflevel` 的先后顺序给数组切片 |
| 内存 | Mach VM、页大小、物理总量可读，估算已用量落在有效范围。本机页大小为 16 KiB | 运行时读取页大小，不写死 4 KiB |
| 压力与 Swap | 压力事件源可创建。工具受限环境中初始压力和 Swap 查询失败，普通用户环境下两者可读，初值符合 Dispatch 标志 | 对每项返回单独状态。尚未验证真实压力变化通知，工具沙箱结果不能直接推断 App Sandbox 行为 |
| 进程 | 探针自身启动标记、占用和 CPU 时间可读。短时自测中，按 Mach 时基换算的 CPU 时间与 `getrusage` 相差小于 5% | 仅验证计时单位，未验证其他进程的访问覆盖率 |
| 网卡、热状态、电池 | 接口目录可读，非回环接口有 64 位收发字段。系统热状态有效，内置电池有当前和最大容量字段 | 尚未验证流量精度、传感器温度、风扇、磁盘 I/O、健康度或功率 |

## 3. 数据获取与计算

下面以 macOS 为主。Rust 采集原始计数、换算单位并区分有效值和不可用原因。前端负责格式化、交互与图表。每个来源保留自己的时间戳和基线，禁止用固定 1 秒代替实际采样间隔。内部统一使用字节和 B/s。界面沿用 [Pico 的格式化规则](../src/utils/format.ts)，以 1024 进位并显示 KB、MB、GB。下文算例用 MiB 明确二进制单位。

### 3.1 CPU 与核心拓扑

| 读数 | macOS 调用 | 计算与边界 |
| --- | --- | --- |
| 整体负载 | `mach_host_self()` → `host_statistics(HOST_CPU_LOAD_INFO)` | 读取 USER、SYSTEM、IDLE、NICE 四个累计 tick。只显示总量时走这条路径 |
| 分核负载 | `host_processor_info(PROCESSOR_CPU_LOAD_INFO)` | 每个逻辑核各有一组 tick。校验返回数量，用同一批分核增量求整机占比，避免同时轮询两个接口 |
| 核心构成 | `sysctlbyname("hw.nperflevels")`，逐级读取 `hw.perflevelN.logicalcpu`，可用时读 `.name` | 启动采集时查询一次，拓扑变化时重新读取。兼容单一核心类型、多于两级及未知名称 |
| 每个核心的类型 | IOKit 只读遍历设备树的 CPU 子节点，在**同一节点**读取 `logical-cpu-id` 和 `cluster-type` | 仅在 ID 唯一、覆盖完整、各类数量吻合且该平台的 Mach 槽位对应关系经过验证时标 P / E。否则显示「核心 1、2…」和已知分组数量 |

```text
U = ΔUSER + ΔNICE       S = ΔSYSTEM       I = ΔIDLE       T = U + S + I
使用率 = 100 × (U + S) / T
用户态 = 100 × U / T    系统态 = 100 × S / T    空闲 = 100 × I / T
```

整机先按状态汇总所有核心的增量，再求比例。分核各用自己的分母。首帧、`T = 0`、计数回退、核数变化、从总量切到分核或反向切换时重新建基线，保留一个空点。用宽整数累加。对 Mach 返回的分配区用 RAII 封装，按返回的元素数乘 `sizeof(integer_t)` 释放，平衡 host 端口引用。

依据见 Apple 的 [CPU 总量](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/host_info.h)、[分核结构](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/processor_info.h)与[性能层级说明](https://developer.apple.com/documentation/kernel/1387446-sysctlbyname/determining_system_capabilities)。设备树映射可参考 [hwloc 的 Darwin 实现](https://github.com/open-mpi/hwloc/blob/master/hwloc/topology-darwin.c)，作为兼容性增强单独验证。

### 3.2 内存、Swap 与压力

通过 `sysctlbyname("hw.memsize")` 取物理内存字节数，通过 `host_page_size` 取页大小 `P`。使用 `host_statistics64(HOST_VM_INFO64)` 一次读出同一时刻的 VM 字段，先转宽整数再乘页大小。下表定义 Pico 自己的显示口径。

| 显示项 | 数据与公式 | 注意事项 |
| --- | --- | --- |
| App 内存（估算） | `max(internal_page_count − purgeable_count, 0) × P` | 基于匿名页估算，不能用所有进程的 RSS 求和 |
| 联动内存 Wired | `wire_count × P` | 与压缩内存分别显示 |
| 已压缩 | `compressor_page_count × P` | 使用压缩器实际占用页数，避免误用压缩前逻辑页数或累计压缩次数 |
| 已用与占比 | `used = appEstimate + wired + compressed`，`100 × used / total` | 与菜单栏用同一结果。总量无效或样本明显越界时标记异常并重读 |
| 文件缓存（估算） | `(external_page_count + purgeable_count) × P` | 独立的可回收量参考，不再加到已用量中。不要把各项强制画成恰好填满物理内存的堆叠图 |
| 已用交换空间 | `sysctlbyname("vm.swapusage")` → `xsw_usage.xsu_used` | 单位为字节。可选展示当前 `xsu_total`，容量可能变化。读取失败不等同于未使用 |
| 内存压力 | `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` 订阅 NORMAL / WARN / CRITICAL | 显示「正常 / 警告 / 严重 / 暂未知」。高使用率与压力等级没有固定的换算关系 |

压力初值可尝试只读 `kern.memorystatus_vm_pressure_level`。这是 XNU 实现细节，按 Dispatch 标志解析，不能套用内核内部枚举。先建立事件源，再读初值，已有更新事件时丢弃迟到的初值。若读取被拒绝，显示「等待系统通知」，不主动施加内存压力。离开面板后取消事件源，重新进入时重读。

公式可对照 [XNU VM 字段](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/vm_statistics.h)、[sysinfo 的 macOS 已用内存算法](https://github.com/GuillaumeGomez/sysinfo/blob/master/src/unix/apple/system.rs)和 [Swap 结构](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/sysctl.h)。Apple 的[活动监视器内存说明](https://support.apple.com/zh-cn/guide/activity-monitor/actmntr1004/mac)用于校对名词，App 与缓存估算不承诺逐字节一致。压力见 [Dispatch 事件](https://developer.apple.com/documentation/dispatch/dispatchsource/memorypressureevent)与 [XNU 初值实现](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_memorystatus_notify.c)。

### 3.3 CPU 和内存进程排行

1. 仅当页面可见且排行区展开时，约每 3 秒枚举一次进程。macOS 可用 `proc_listallpids` 获取 PID，以 `proc_pid_rusage(RUSAGE_INFO_V0)` 一次取得用户、系统时间、启动标记和物理占用。调用只允许读操作。
2. 以 `(pid, ri_proc_start_abstime)` 标识进程实例。每轮记录单调时间。新进程首帧可参与内存排行，CPU 需等第二帧。每轮剔除已退出实例，不跨 PID 复用计算。
3. 使用 `mach_timebase_info` 的 `numer / denom` 把 Mach 时间换算成纳秒，`CPU% = 100 × Δ(ri_user_time + ri_system_time) × numer / denom / ΔelapsedNs`。一个核心满载计 100%，多线程进程可超过 100%。整机卡片仍为 0–100%。
4. macOS 内存优先用 `ri_phys_footprint` 并标「物理占用」。若平台只提供 RSS，整榜统一改为「常驻内存 RSS」。避免同一榜单混合两种口径，也不要把榜单总和当整机用量。
5. 一次扫描维护两个大小为 5 的小顶堆，只给入榜实例解析简短名称并核对启动标记。进程消失、权限不足或读取失败时跳过，展示「仅含可读取进程」。隐私模式下在 Rust 端就替换为会话内匿名标签，移除 PID 和原名。
6. 不查询进程启动参数、环境变量、完整路径，也不为榜单触发图标提取或写入流量维表。关闭排行后释放进程时间基线、名称和匿名映射。

[libproc.h](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/libproc.h) 明确提示接口可能变化。将其封装在可关闭的 macOS 适配器里，按目标签名和沙箱环境验证。字段见 [rusage_info_v0](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/resource.h)。其他平台可用 [sysinfo 的进程刷新选项](https://docs.rs/sysinfo/latest/sysinfo/struct.ProcessRefreshKind.html)与 [Process 指标](https://docs.rs/sysinfo/latest/sysinfo/struct.Process.html)，只刷新 CPU 和内存。使用库时核对其系统调用和权限边界。

### 3.4 网卡与 Mihomo 对照

**网卡层看设备收发，Mihomo 层看内核观测到的连接增量。** 两者可同时包含同一笔下载。代理封装、重传、局域网、多跳隧道、短连接遗漏和采样时间差都会改变读数。不能相加，也不能用差值断言「漏代理」「绕过代理」或「真实直连量」。现有统计口径见 [DATA_AND_COUNTING.md](DATA_AND_COUNTING.md)。

| 步骤 | macOS 实现与规则 |
| --- | --- |
| 识别接口 | 通过 [SystemConfiguration](https://developer.apple.com/documentation/SystemConfiguration/SCNetworkInterfaceCopyAll%28%29) 枚举接口，用 BSD 名关联类型，结合路由接口表补齐虚拟、回环和未知接口。不要假定第一个接口一定是 Wi-Fi |
| 状态 | 读取 `ifm_flags` 的 UP、RUNNING、LOOPBACK 标志，结合动态存储中的 Link / Active 判断链路。明确区分停用、链路可用、断开、未知。链路可用不保证能访问互联网 |
| 计数 | 调用 `sysctl([CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST2, 0])`，按记录长度遍历 `RTM_IFINFO2`。从 `if_msghdr2.ifm_data` 取 64 位 `ifi_ibytes` 和 `ifi_obytes`。校验版本、长度、缓冲区边界和对齐，接口变化导致空间不够时限次重试 |
| 速率 | 每个接口各自维护原始收发字节和单调时间。下载 B/s = Δ接收字节 ÷ 实际秒数，上传同理。先分接口差分，再汇总有效速率。绝不对动态接口集合的累计和直接差分 |
| 累计 | 标为「接口累计」，对应系统当前计数周期，接口重建或系统重启可能清零。首帧即可显示。避免误称为今日累计、Pico 启动以来或历史账单 |
| 默认合计 | 只合计明确识别的物理数据接口，虚拟隧道、回环、桥及其重复层、点对点辅助接口和未知类型均不默认计入。物理链路聚合只取一层。无可识别物理接口时给出选卡入口 |
| 变更 | 运行时用索引、名称及实例代次区分接口。接口消失、重新出现、身份改变、计数回退或唤醒时重置相应基线。部分缺样提示覆盖不完整，全部缺样时为 `—` |
| 对照 | 沿用 `latestTick()` 的 `upRate/downRate/ts/connected`，补充后端暂停状态。显示源名称和采样时间。暂停、断开或超过有效期时停止沿用旧速率，不切换来源 |

**计算示例**　某物理接口在 2 秒内接收 16 MiB，隧道在同一时间接收 15 MiB，Mihomo 最近一帧显示 7.2 MiB/s。摘要显示物理网卡 8 MiB/s，隧道行显示 7.5 MiB/s，Mihomo 独立显示 7.2 MiB/s。物理接口多出 0.8 MiB/s 无法直接归因。

Darwin 的接口记录见 [NET_RT_IFLIST2](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/socket.h)、[if_msghdr2](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/net/if.h) 和 [if_data64](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/net/if_var.h)。普通 `if_data` 的字节字段只有 32 位，高速网络下很快回绕。

### 3.5 热状态、温度与风扇

**系统热状态始终独立于温度显示。** 先读取 [ProcessInfo.thermalState](https://developer.apple.com/documentation/foundation/processinfo/thermalstate-swift.property)，再注册 [thermalStateDidChangeNotification](https://developer.apple.com/documentation/foundation/processinfo/thermalstatedidchangenotification)。将 [nominal / fair / serious / critical](https://developer.apple.com/documentation/foundation/processinfo/thermalstate-swift.enum) 映射为四档文案。切页或停采时解绑。没有摄氏度数据也可以给出有意义的系统提示，禁止根据热状态换算温度。

| 目标 | 候选读法 | 发布条件与降级 |
| --- | --- | --- |
| CPU / GPU | 用 `IOServiceMatching("AppleSMC")` 查找服务，`IOServiceOpen` 后经 `IOConnectCallStructMethod` 只读已验证键的元信息和数据。Apple Silicon 可另评估 HID 温度服务 | 先确认键的物理含义、数据类型和单位。多探头默认取有效读数最高值并明确标「CPU 最高温」，单个簇探头不能冒充某个核心 |
| SSD | 优先使用已验证的存储温度探头。对声明 `NVMe SMART Capable` 的设备，可评估 SDK 的 `NVMeSMARTLibExternal.h` 和 `SMARTReadData`，读取[综合温度](https://github.com/linux-nvme/libnvme/blob/master/doc/rst/types.rst)并从 K 减 273.15 得到 °C | 独立标为「SSD 综合温度」。只在已确认可读且不会唤醒休眠盘时低频采样，建议不快于 60 秒。无效值、桥接不支持或设备归属不明时隐藏 |
| 电池 | 用 `IORegistryEntryCreateCFProperty` 尝试读取内置电池服务的 `Temperature`。部分机型按百分之一摄氏度编码，可对照 [Stats 电池实现](https://github.com/exelban/stats/blob/master/Modules/Battery/readers.swift) | 只对已核对编码的机型换算。单位不明则隐藏，不能用机壳温度替代 |
| 风扇 | 读取风扇数量和逐风扇实际转速，如已验证的 `FNum`、`F0Ac`，按返回类型解码 | 无风扇机型隐藏。存在风扇且合法读数为 0 时展示 0 RPM。只读实际值，不访问控制功能 |

建议将传感器作为独立可关闭的适配器。按需探测一次，缓存已识别的键、类型和能力。运行时只读已选类别，验证返回长度、类型、有限值及各探头合理范围。失败时按来源退避，睡眠唤醒或硬件变化后重新探测。未知机型先提供热状态，绝不猜测温度。注意 [IOKit 头文件](https://github.com/apple-oss-distributions/IOKitUser/blob/main/IOKitLib.h) 中 `kIOMainPortDefault` 从 macOS 12 才可用。兼容 11.0 时，在明确接受默认端口的接口传 `MACH_PORT_NULL`，避免无条件链接新版符号。

SMC 键名和 HID 路径存在机型差异，不能按稳定公开接口承诺覆盖率。可参考 [Stats 的传感器说明](https://github.com/exelban/stats/blob/master/README.md)、[机型键表](https://github.com/sebhildebrandt/macos-smc/blob/main/docs/smc-keys.md)及 [iSMC 的读取方式](https://github.com/dkorunic/iSMC)。这些是社区实现。上线前需核验目标分发环境、依赖许可证和实机表现。避免把命令行工具、管理员权限或常驻特权服务作为基础功能的依赖。

### 3.6 磁盘与电池扩展

| 指标 | 获取方式 | 计算与边界 |
| --- | --- | --- |
| 容量、可用空间 | [sysinfo::Disks / Disk](https://docs.rs/sysinfo/latest/sysinfo/struct.Disk.html) 或本地卷 `statfs` | 默认显示系统数据卷。APFS 共享容器的卷容量不能直接相加。过滤网络卷、伪文件系统和重复挂载 |
| 读写速率 | IOKit 枚举 `IOBlockStorageDriver`，读取 [Statistics 的 Bytes (Read) 与 Bytes (Write)](https://github.com/apple-oss-distributions/IOStorageFamily/blob/main/IOBlockStorageDriver.h) | 按设备实例去重，分别计算 Δ字节 / Δ秒。容量以卷为单位，I/O 以设备为单位。映射不可靠时分开列出，只能拿到容量就只展示容量 |
| 电量和供电 | `IOPSCopyPowerSourcesInfo` → `IOPSCopyPowerSourcesList` → [IOPSGetPowerSourceDescription](https://developer.apple.com/documentation/iokit/1523867-iopsgetpowersourcedescription) | 筛选存在的内置电池，电量 = 当前容量 / 最大容量 × 100%。同时看电源来源和充电标志，区分电池供电、充电中、接电未充、已充满 |
| 健康与循环 | 先读 [IOPSKeys](https://github.com/apple-oss-distributions/IOKitUser/blob/main/ps.subproj/IOPSKeys.h) 的健康描述。可用时补充 [IORegistry 电源字段](https://github.com/apple-oss-distributions/xnu/blob/main/iokit/IOKit/pwr_mgt/IOPMPowerSource.h) 的 `CycleCount`、满充容量和设计容量 | 两个容量来自同一电池、同单位且设计容量大于零时，估算健康度 = 满充容量 / 设计容量 × 100%。不能把 IOPS 归一化后的 100 与 mAh 相除 |
| 充放电功率 | 读取同一电池同一时刻的电压 mV 和带符号电流 mA | `W = mV × mA / 1,000,000`，保留符号并核验方向。显示「电池充入 / 放出」，避免混用适配器额定功率或整机功耗。字段缺失时仅显示状态 |

电源变化优先采用 IOPS 通知。复制返回的 CF 对象、IOKit 服务、迭代器、通知令牌和连接句柄都要按所有权规则释放。桌面机没有内置电池时整块隐藏。

## 4. 平台支持

[当前依赖](../src-tauri/Cargo.toml)尚未直接引入 `sysinfo`。[打包配置](../src-tauri/tauri.conf.json) 的 macOS 最低版本为 11.0，[发布矩阵](../.github/workflows/release.yml) 还覆盖 Intel Mac、Windows 和 Linux。建议 macOS 使用原生数据源，Windows / Linux 优先用 `sysinfo` 补齐基础能力。保留统一的数据协议，按字段决定是否展示。

| 模块 | macOS | Windows | Linux |
| --- | --- | --- | --- |
| CPU | Mach 总量、分态、分核，拓扑按能力 | 基础负载和分核用 `sysinfo`。分态可用 [GetSystemTimes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getsystemtimes)，Kernel 已含 Idle，系统态需减去 Idle。超过 64 处理器时核对处理器组范围 | 基础用 `sysinfo`。分态读 [proc_stat](https://man7.org/linux/man-pages/man5/proc_stat.5.html)，明确 nice、iowait、irq 等口径，避免重复计入 guest |
| 内存与排行 | Mach VM、压力事件、可读进程的物理占用 | `sysinfo` 总量、已用、可用的交换统计及进程 RSS | 同左。可选扩展系统原生压力数据，保留平台标签 |
| 网络 | 64 位路由统计及接口类型 | [GetIfTable2](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/nf-netioapi-getiftable2) 的 [MIB_IF_ROW2](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/ns-netioapi-mib_if_row2) 提供状态、类型及 64 位收发量 | [rtnetlink / rtnl_link_stats64](https://docs.kernel.org/networking/statistics.html) 补充接口属性与计数 |
| 温度、风扇 | 热状态优先，硬件按机型 | 基础版隐藏未验证读数，不安装驱动 | 通过 [hwmon](https://docs.kernel.org/hwmon/sysfs-interface.html) 读取存在且单位已知的温度与风扇字段 |
| 磁盘与电池 | 见 3.6 | 容量用 `sysinfo`，电量用 [GetSystemPowerStatus](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getsystempowerstatus) | 容量用 `sysinfo`，电池用 [power_supply](https://docs.kernel.org/power/power_supply_class.html) 并按内核单位转换 |
| 菜单栏 | 原生文字与图形，可点击 | [Tauri 不支持托盘标题](https://docs.rs/tauri/latest/tauri/tray/struct.TrayIcon.html#method.set_title)，走工具提示或菜单摘要 | 标题受桌面环境影响，始终保留菜单入口，能力不足时禁用图形和双行 |

- 依赖选择先用最小功能集验证编译、最低系统版本、二进制体积和后台开销，再锁定兼容版本。macOS 的 `libc`、Mach、`objc2` 及框架绑定按目标显式声明，所有平台专属代码和链接放在对应 `#[cfg(target_os = "...")]` 分支。
- 复用长生命周期的 [System](https://docs.rs/sysinfo/latest/sysinfo/struct.System.html)，只刷新需要的类别，遵守最小 CPU 采样间隔。跨平台网卡回退用 [NetworkData](https://docs.rs/sysinfo/latest/sysinfo/struct.NetworkData.html) 的 `total_received/total_transmitted`，对累计值差分一次。只有增量时直接除时间，禁止二次差分。
- 若无法确定物理类型，仅提供分接口视图。某平台提供总体使用率时不强求还原 macOS 的分项或压力等级。平台适配失败必须保留可工作的其他指标。

## 5. 采集与通信

### 5.1 独立采集，复用现有窗口和菜单栏

```mermaid
flowchart TB
  Settings["settings.json 与 settings_tx"] --> Demand["合并当前采样需求"]
  Visibility["原生窗口状态 + system 页面订阅"] --> Demand
  Demand --> Scheduler["Rust 调度器 · 按来源到期"]
  Scheduler --> Fast["CPU / 内存 / 网卡"]
  Scheduler --> Slow["进程 / 传感器 / 磁盘 / 电池"]
  Events["压力与热状态事件"] --> Latest["最新系统样本与差分基线"]
  Fast --> Latest
  Slow --> Latest
  Latest -->|可见且已订阅| Channel["Tauri Channel"]
  Channel --> UI["SolidJS · 最多 5 分钟曲线"]
  Latest --> Tray["唯一的菜单栏渲染入口"]
  Engine["现有 Mihomo 采集器"] --> Tick["已有 latest_tick"]
  Tick --> Tray
  Tick -->|已有波形订阅| UI
  Engine --> DB["已有流量统计与 SQLite"]
```

- 新增 `src-tauri/src/system_monitor/`。建议分为 `model.rs`（读数和能力）、`scheduler.rs`（需求与时间）、`delta.rs`（差分与重置）、`macos/`（原生适配）和 `portable.rs`（通用适配）。使用可替换的数据源和时钟，单元测试不依赖真实硬件。
- [AppState](../src-tauri/src/state.rs) 新增独立的 `system_subs`、需求变更通知、最新摘要和必要的原生可见状态。沿用全局 `next_sub_id`、`settings_tx`、`shutdown_tx`。启动时读取当前设置，静默启动只配置用户已选的菜单栏指标。
- 调度器只聚合指标、频率和可见性，不把完整设置、控制器地址或密钥传给数据源。菜单栏只读 Rust 摘要。现有 `RealtimeWaveTick` 不承载系统进程、网卡列表或每核数组。
- 系统指标不进入 `SecondRingBuffer`、`MinuteAccumulator` 或 SQLite，不触发 `trigger_flush_async`，不新建 WebSocket 或 HTTP 客户端。页面可见时继续使用 App 已有的一条 Mihomo 波形订阅。

### 5.2 初版需求与频率矩阵

此表记录早期设想。实施后的[采样周期表](SYSTEM_MONITOR_SUPPORT.md#采样与隐私)区分常驻趋势、右键摘要和面板详情。

| 运行状态 | 系统采样 | 系统面板 IPC |
| --- | --- | --- |
| 静默启动、窗口隐藏或其他页面，菜单栏关闭 | 等待订阅、设置或退出信号。零周期性系统采样 | 0 |
| 只启用 Mihomo 网速 | 复用现有帧，按设置限制标题更新频率。断连、暂停立即清理该段 | 0 |
| 只启用菜单栏系统指标 | 只读勾选的总 CPU、已用内存、选定网卡或已验证的温度。无进程扫描、分核获取和曲线维护 | 0 |
| 系统资源页可见 | CPU、内存、网卡默认每 1 秒。分核只在详情展开时取，排行约 3 秒，压力和热状态由事件更新 | 默认每秒至多一个合并数据帧 |
| 可选详情展开 | CPU、GPU 温度与风扇建议 3–5 秒，磁盘 I/O 2 秒，容量与 SSD 温度 60 秒，电池 15–30 秒或状态变更。收起即移除需求 | 合并入面板帧，保留各字段的实测时间 |
| 面板和菜单栏同时使用 | 对每项取两者需要的较短周期，并遵守来源的最低间隔。一次读取共用，按各自节奏显示 | 不重复订阅或采样 |

**例如**，菜单栏设为 5 秒显示 CPU 和内存。面板打开时两项每秒采一次，菜单栏每 5 秒显示最近一个有效样本，不做 5 秒均值。关窗后转为每 5 秒只采两项摘要。温度读取若限制在每 3 秒一次，菜单栏即使选择 1 秒也复用有效缓存，设置页提示实际频率。

### 5.3 调度、异常与释放

1. **按需唤醒。** 以 `watch` 或等效通知维护订阅选项。用 `tokio::select!` 等待设置、订阅、退出、事件或最近到期时间。没有需求就不设置周期定时器。需求变化时按来源重算，避免所有慢指标跟着 1 秒时钟刷新。
2. **隔离慢调用。** 阻塞采样放入受限工作线程或 `spawn_blocking`。基础指标与进程、硬件分开执行。每个来源最多一个在途任务，繁忙则跳过本轮。超时只丢弃迟到结果，底层任务退出前不再排同类任务。仅在锁内交换摘要，锁外做 OS 调用、Channel 发送与 AppKit 操作。
3. **防止出现假峰值。** 使用单调时间计算差分，Unix 毫秒用于展示。对休眠唤醒通知、时钟跳变、计数回退、接口重建、来源切换或间隔大于预期 3 倍的情况重建受影响的基线。定时任务错过周期时跳过补跑。唤醒后重新获取能力和事件初值。
4. **双重停采。** SolidJS 仅在 `activePage() === "system" && windowVisible() && !document.hidden` 时订阅，`onCleanup` 取消。原生侧在隐藏、最小化或销毁时同步撤销面板需求，拒绝迟到的订阅。macOS 最小化 / 恢复及应用隐藏需补原生通知，其他平台核对窗口最小化状态。失焦本身不代表窗口不可见。
5. **避免旧数据回流。** 退出页面、窗口隐藏、切换隐私模式时递增订阅代次，异步结果在提交与发送前再次核对。恢复时重新订阅，使用最新可用摘要快速显示。若 `invoke` 返回时页面已销毁，立即取消刚返回的 ID。通道失败或窗口销毁也要清除订阅。
6. **有界缓存。** Rust 仅保留每来源最新值、必要差分基线和可见期进程表。前端只存总 CPU、内存和当前选定网速等标量曲线，按时间裁剪至 300 秒且每条最多 300 个点。切换接口时清空该曲线。排行、分核及接口列表只留最新一份。停采时销毁图表、监听器、临时数据和不再需要的适配器。
7. **选择性降级。** 临时失败按来源退避，连续失败达到阈值标为过期。无支持或明确被拒绝的指标退出轮询，直到手动重试、相关硬件变化或环境重建。过期值不参与求和、排序或图表。退出时不阻塞 Pico 原有的流量刷盘。

### 5.4 IPC 与数据契约草案

复用 [Tauri Channel](https://v2.tauri.app/develop/calling-frontend/#channels) 与现有 [TypeScript 订阅封装](../src/ipc/channels.ts)。命令名和字段均为拟议接口。

| 操作 | 请求与响应 | 约束 |
| --- | --- | --- |
| `get_system_capabilities` | 返回平台、各模块支持等级、可选展示方式、最小采样间隔、原因码 | 读取缓存或做一次轻量探测。打开设置不触发全进程扫描或长期订阅 |
| `subscribe_system_monitor` | 输入 `options`、`onEvent`，返回 `{subId, epoch, capabilities, initial}` | 可选分核、排行、传感器等。先注册后取快照，`initial` 可空。只准主窗口请求已知选项 |
| `update_system_monitor` | `{subId, options}` 更新展开项，不用销毁基础订阅 | 校验 ID 所属窗口，去重，服务端决定刷新下限与排行数量 |
| `unsubscribe_stream` | 复用现有 `{subId}` | 同步扩展 Rust 的移除逻辑，幂等清理 `system_subs` 并唤醒调度器 |
| `get_settings / save_settings` | 扩展 `AppSettings`，继续使用已有原子保存 | 改监控设置不能重连控制器、清空历史或改动最近代理切换记录 |
| `take_pending_navigation` | 前端监听就绪后一次性读取待处理导航目标 | 解决静默启动后第一条导航事件过早到达的问题 |

建议读数使用带状态的联合类型。以下是基础帧的字段示意，Rust 用 `serde` 转为 camelCase。

```ts
type Reading<T> =
  | { state: "ok", value: T, sampledAtMs: number }
  | { state: "warming" | "unsupported" | "denied" | "stale" | "error",
      reason: string, sampledAtMs?: number }

type MonitorFrame = {
  epoch: number
  seq: number
  tsMs: number
  cpu: Reading<{ busyPct: number, userPct?: number, systemPct?: number,
                 idlePct?: number, cores?: CoreLoad[] }>
  memory: Reading<{ totalBytes: number, usedBytes: number,
                    appEstimateBytes?: number, wiredBytes?: number,
                    compressedBytes?: number, cacheEstimateBytes?: number }>
  swapUsedBytes?: Reading<number>
  pressure?: Reading<"normal" | "warning" | "critical">
  interfaces: Reading<InterfaceSample[]>
  thermal?: Reading<"nominal" | "fair" | "serious" | "critical">
  processes?: Reading<ProcessRanks>
  sensors?: Reading<SensorSample>[]
  mihomoPaused: boolean
}
```

- `CoreLoad` 含逻辑 ID、可选类型与负载。`InterfaceSample` 含会话 ID、显示名、类型、链路、聚合资格、上下行 B/s、累计接收与发送。速率允许单独缺样。大累计计数以十进制字符串传输，Rust 先用 `u64` 做差分，避免 JS 安全整数上限造成误差。
- `ProcessRanks` 含两张限长榜单及计量口径。`SensorSample` 含来源、设备类别、显示标签、汇总方式、数值和单位。指标能力、采样失败和真实零值必须可以区分。错误使用可翻译的原因码，避免透传系统错误中的路径或身份信息。
- `epoch + seq` 用于拒绝旧订阅和迟到的初值。Rust 待发送队列只留最新帧。慢来源保留自己的 `sampledAtMs`，避免把旧样本标为刚采集。图表按真实采样时间去重，用 `null` 显式断开缺口，禁止补零或跨空窗插值。
- 前端用 `batch` 更新，uPlot 以 `setData` 增量刷新，沿用 [chartScale.ts](../src/utils/chartScale.ts) 的单调曲线和缺口处理。百分比固定 0–100，网速沿用现有速率尺度。在 [app.css](../src/styles/app.css) 取色，图标用 [Icons.tsx](../src/components/common/Icons.tsx)，动态数值使用 `tabular-nums` 和稳定宽度。

## 6. 菜单栏与设置

### 6.1 界面和默认行为

在「设置 → 通用」增加「菜单栏与监控」分组。上方显示中英文都可用的静态预览，下方为指标开关、拖动排序和键盘可用的上移 / 下移按钮，最后选择样式、刷新间隔和左键行为。预览用示例数值，打开设置本身不启动监控。

| 配置 | 规则 |
| --- | --- |
| 可见与排序 | `enabled` 决定哪些指标可见，`order` 保存完整顺序。临时不支持的指标保留偏好但不占菜单栏宽度。全部关闭时保留原 Pico 图标与菜单 |
| 网络来源 | 可选 Mihomo 观测、物理网卡合计、指定接口。指定接口消失时显示不可用并提示重新选择，不自动切换到另一来源。设备标识用本地非敏感接口键，不保存 MAC、SSID 或 IP |
| 网络显示 | 保留旧「下载优先」。新增「主方向」比较上下行，连续两次另一方向明显更高再切换，避免反复翻转。双行模式同时显示上行和下行 |
| CPU 与内存 | 两者同为百分比时，纯数值模式保留可区分的短标签和完整辅助说明。CPU 支持百分比、负载条。内存支持百分比、已用 GB，单位和页内格式一致 |
| 温度 | 选择一个已验证来源，如 CPU 最高温。无探头不显示 °C，不用热状态填充。设置中解释原因 |
| 频率 | 仅接受 1、2、3、5 秒。新配置建议 2 秒，旧网速迁移保留 1 秒。与 `overviewRefreshSec` 相互独立 |
| 点击 | 默认左键显示主窗口、右键弹出原菜单。新增「左键打开系统资源」选项和菜单直达项。在可区分点击区域的原生样式中，图标打开主窗口，点击指标定位其详情 |
| 空闲和异常 | 有效空闲显示 0。启用的单项暂时不可用时显示等宽占位。旧网速模式继续在断连、暂停时隐藏网速。其他正常指标不受影响 |

### 6.2 设置结构与兼容迁移

以下为开启三个指标后的示例。新安装默认 `enabled: []`。

```json
{
  "monitor": {
    "version": 1,
    "enabled": ["network", "cpu", "memory"],
    "order": ["network", "cpu", "memory", "temperature"],
    "intervalSec": 2,
    "style": "iconValue",
    "network": { "source": "physical", "interfaceKey": null, "mode": "dominant" },
    "cpuMode": "percent",
    "memoryMode": "percent",
    "temperatureSource": "cpuMax",
    "leftClick": "showMain"
  }
}
```

1. 新字段缺失时才走迁移。`showTraySpeed = true` 转为只开 `network`，来源 `mihomo`，模式 `downloadFirst`，1 秒，保留原格式和点击行为。`false` 或缺失则全关。显式保存的 `enabled: []` 优先，不能被旧布尔值重新打开。
2. 建议过渡期保留旧字段，仅在菜单栏已启用 Mihomo 网速时镜像为真。新逻辑统一读取规范化后的 `monitor`，避免旧布尔值和新数组驱动两套更新。
3. 对监控子对象独立容错解析。过滤未知或重复项，补齐排序，校验频率和枚举。未知版本保留原对象并暂不启用未知功能。只有设置真正变化时才原子保存，无需在每次启动或采样时写文件。
4. 复用 [updateAppSettingsPatch](../src/stores/appStore.ts) 的队列，用函数式更新基于最新配置合并嵌套对象。拖动结束后一次保存，失败恢复到上次成功配置。后端变化通知只重算有差异的采样需求，切换语言不应重置基线。

### 6.3 原生渲染和唤起

- **一个渲染入口。** 把 `refresh_tray_title_only` 与 `refresh_tray_presentation` 中的标题写入汇合到同一渲染器，保留菜单项的差异更新。接收最新 Mihomo 速率、系统摘要和设置，先按刷新周期合并，再比较最终字符串或图形参数。仅状态切换、配置变化和过期清理绕过节流，成功设置后再更新 `TrayRenderCache`。
- **单行先交付。** 使用 [Tauri TrayIcon](https://docs.rs/tauri/latest/tauri/tray/struct.TrayIcon.html) 的 `set_title` 作为文字路径。macOS 在主线程配置 [NSStatusItem](https://developer.apple.com/documentation/appkit/nsstatusitem) 的固定宽度及按钮等宽数字字体。原生控件不受 CSS 的 `tabular-nums` 影响。各列按最大示例预留，跨单位先舍入再检查进位。窗口变窄时先缩短单位和小数，再按末位优先折叠到菜单。
- **双行和图形。** 当前锁定的 Tauri 2.13.1 提供 [with_inner_tray_icon](https://docs.rs/tauri/latest/tauri/tray/struct.TrayIcon.html#method.with_inner_tray_icon)，`tray-icon` 0.27.0 在 macOS 提供 `ns_status_item()`。建议在同一个按钮绘制固定点宽的模板图，保留点击、深浅色、缩放和辅助功能。不要新建第二个状态栏图标。更新布局后验证 Tauri 点击区域随按钮宽度同步，原生句柄丢失时回退单行。升级依赖时复核该路径。
- **静默启动导航。** 托盘先保存一次性目标及递增 ID，再调用 `show_or_create_main_window`。复用 `pico://navigate` 通知已存在窗口。新窗口在监听注册完毕后主动取待处理目标。两个路径以同一 ID 去重，普通唤起不能重复跳上一次页面。目标页与指标都使用白名单。
- **隐私与可访问性。** 隐私模式同步清空旧排行、悬停提示和无障碍标签里的身份信息。指标提供可读名称和单位，颜色之外保留文字。设置使用 [中英文词典](../src/i18n/index.ts)，托盘的 Rust 双语标签同步更新。

## 7. 开发与验收

### 7.1 建议按可独立验证的变更拆分

| 顺序 | 主要文件与任务 | 完成条件 |
| --- | --- | --- |
| 1　采集基础 | `src-tauri/Cargo.toml`、`src-tauri/src/system_monitor/`。定义指标、状态、能力和假时钟，实现 CPU、内存、网卡、热状态及平台回退 | 固定样本能重算出预期结果。非 macOS 构建不链接 Apple 框架。确认 macOS 11.0 兼容路径 |
| 2　生命周期和 IPC | `state.rs`、`lib.rs`、`macos/window.rs`、`ipc/commands.rs`、`ipc/channels.rs`。订阅、合并需求、隐藏停采、退出清理 | 断开 Mihomo 后功能独立。无需求时无周期任务和系统 IPC。旧订阅与慢调用结果无法回流 |
| 3　面板与排行 | 新增 `src/pages/SystemResourcesPage.tsx`、`src/stores/systemMonitorStore.ts`、`src/components/system/`。更新 `App.tsx`、`VibrancySidebar.tsx`、`CommandPalette.tsx`、图标、词典、隐私逻辑及进程适配器 | `⌘4` 不变，`⌘5` 可用，支持网卡对照、分核、两张榜单和缺样。静态页面按需加载 |
| 4　菜单栏首版 | `config.rs`、`collector/engine.rs`、`macos/tray.rs`、`SettingsPage.tsx`、`appStore.ts`、浏览器预览默认值与测试 | 完成旧设置迁移、可排序数值、单行样式、来源、频率和跳转。升级后网速行为保持一致 |
| 5　增强能力 | 独立提交传感器适配器与原生图形渲染器，分别保留特性开关及回退路径 | 有明确的机型验证表和失败行为。双行、CPU 负载条、温度、风扇和区域点击通过实机验收 |
| 6　可选扩展 | 磁盘、电池、Popover 可分别评审和发布 | 单项禁用后不产生后台工作，拔插、无电池和权限受限场景可用 |

每次增改 IPC 都同步 [Rust 命令](../src-tauri/src/ipc/commands.rs)、[Channel](../src-tauri/src/ipc/channels.rs)、[generate_handler!](../src-tauri/src/lib.rs)、[主窗口能力配置](../src-tauri/capabilities/default.json)、[TS 类型](../src/ipc/types.ts)、[命令封装](../src/ipc/commands.ts) 和 [订阅封装](../src/ipc/channels.ts)。按 [Tauri capabilities 规则](https://v2.tauri.app/security/capabilities/) 核对真实窗口权限和描述，Rust 同时检查调用窗口。不要给自定义命令虚构 `core:*` 权限或开放通用 shell 执行能力。

**首版发布条件**为第 1–4 步通过下表。完成 Issue 核心范围还需第 5 步。第 6 步可单独排期。

### 7.2 正确性与回归用例

| 场景 | 通过标准 |
| --- | --- |
| CPU 数学 | 两帧增量 USER 20、NICE 5、SYSTEM 15、IDLE 60，结果为使用 40%、用户 25%、系统 15%、空闲 60%。首次、回退、零分母都无假零或尖峰 |
| 内存换算 | 分别用 4 KiB 和 16 KiB 页测试。匿名 100 页、可清除 10 页、联动 20 页、压缩 5 页，已用 115 页。缓存不重复相加。Swap 有效零与拒绝读取两种 UI 不同 |
| 排行 | 2 秒内进程消耗 3 秒 CPU 显示 150%。新 PID、PID 重用、同名进程、进程退出、无权限均不会污染下一轮。隐私切换后旧帧不泄露名称 |
| 网络 | 物理网卡和 TUN 同时有流量时只计物理层。测试 64 位大计数、接口增删、重连归零、休眠、非整秒间隔和仅虚拟网卡的机器。指定接口消失时不悄悄改来源 |
| 离线与暂停 | 无控制器、连接中断、手动暂停、恢复时，OS 采集与标题继续，只有 Mihomo 段改变。原有流量统计、历史筛选、覆盖率、连接快照和写盘节奏无回归 |
| 生命周期 | 静默启动无 WebView，首次菜单跳转命中目标。连续切页、隐藏、最小化和重开 20 次，没有重复订阅。隐藏后无新的面板采样与推送，已在途工作结束后无派生任务 |
| 设备与异常 | 至少覆盖 Apple Silicon 无风扇和有风扇机型、Intel Mac、无电池设备、Windows、Linux。未知设备、坏值、缺键、传感器超时、磁盘拔插均不阻塞其他卡片 |
| 设置 | 旧开、旧关、缺字段、新空列表、损坏子对象、重复顺序、非法间隔、保存失败和重启后检查。有旧设置时控制器信息、收藏和最近切换记录保留 |
| UI | 中英文、亮暗主题、最小窗口、缩放和刘海屏实测。0 → 100%、KB → MB、单位舍入或主方向反转时菜单栏不跳宽。左右键和指标边缘点击正确，曲线平滑且不跨缺口，控制台零错误 |
| 实机对照 | 用活动监视器比对同时间窗的 CPU 和内存趋势，用同一接口的系统累计收发量验证差分。统一时间、单位和进程内存口径后再判断偏差。只用系统公开热状态验热等级，具体温度按同一探头对照 |

### 7.3 后台开销与工程检查

以下为初版预算，尚无成品基准数据。复验当前版本时，应按[实际后台采样范围](SYSTEM_MONITOR_SUPPORT.md#采样与隐私)统计调用次数，分别记录采样频率与菜单栏重绘频率。将「默认全关」与「主动开启监控」单独测量。

| 测量场景 | 目标 |
| --- | --- |
| 默认关闭且隐藏 | 系统模块新增定时采样、进程扫描、网络请求、IPC 推送、周期写盘全部为 0。WebKit 无持续脚本或渲染工作，CPU 接近空闲 |
| 默认后台成本 | 相同负载下 Pico 主进程与专属 WebView 合计平均 CPU 增量目标 ≤ 0.1 个百分点，上限 0.3 个百分点，单核计 100%。静默从未开窗的内存增量上限 20 MB，开窗后隐藏的增量上限 60 MB |
| 隐藏且只开 CPU，每 5 秒 | 稳态 60 秒应约 12 次总量读取，允许窗口边界相差 1 次。其他系统来源和面板 IPC 为 0。显示值相同不写新标题 |
| 面板与菜单栏共用 CPU | 1 秒面板加 5 秒菜单栏，稳态每分钟约 60 次 CPU 采样。菜单栏最多约 12 次常规刷新。关闭面板后立即恢复菜单栏周期 |
| 主动监控 | 分别测 1 / 2 / 3 / 5 秒、全开、仅网络、进程展开、传感器失败。记录采样耗时、唤醒次数、帧体积、标题实际更新、WindowServer 开销和能耗。关闭后恢复默认预算 |

- 用相同编译选项的 Release 基线和候选包、相同合成输入、独立 `PICO_DATA_DIR` 串行比较。分别覆盖网络空闲、稳定流量和高连接数。预热 5 分钟，每轮稳态至少 15 分钟，交替 3 组取差值中位数。保留峰值、长时趋势及平台、硬件、电源和设置记录。
- Rust 单测覆盖差分、调度、退订、配置容错和原生解析。前端纯函数测试纳入 [tests/overview.test.mjs](../tests/overview.test.mjs) 或同步扩展 [Makefile](../Makefile) 的测试入口。后续实现涉及 Rust 时先运行 `make fmt`，用 `make check` 通过构建、前端测试、格式、Clippy 和 Rust 测试。
- 交互验证只用 `make dev-isolated`，不与生产实例共享数据。发布前 `make build`，复核三平台 CI、两种 Mac 架构和安装包。对尚无实机结果的项目明确标注待验证，不能用编译通过替代硬件支持结论。
