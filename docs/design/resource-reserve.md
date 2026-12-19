# Aero Music · 视觉与字体资源预留（Round 1 · design-m4）

> **范围**：本文件是第 1 轮（后端地基）里的**架构级视觉/字体预留**，供第 4–5 轮前端直接落地。本轮不交付任何 UI，不改源码，不承诺契约外的后端功能。
> **配套**：`tokens.json`（机器可读 token，唯一色值/尺寸来源）、`placeholder-concept.svg`（占位图概念预览）、`verify_tokens.py`（对比度校验，可复跑）。
> **读者**：第 4–5 轮前端。桌面 = Tauri 2 + WebView2，移动 = Flutter + Rust FFI（备选 Tauri 2 mobile），见 `docs/decisions/tech-selection.md` §9–§10。
> **红线**：`用户数据安全 > 正确稳定 > 好用 > 速度与低开销 > 功能丰富 > 装饰`。好用压倒一切，丰富而不极简。
> 模型：MiniMax M4（design-m4）。

## 0. 速览

| 项 | 结论 |
|---|---|
| 概念 | 一张摊开的航天器总装图：暖纸面（或深色蓝图）+ 墨线分出的平面 + 一个信号色。线稿只标"身份与状态"，不压在内容上 |
| 默认强调色 | `#C26B4E` 信号橙（= 后端 `UiSettings.accent` 默认值）；备选：轨道青 `#3F7F86`、星图蓝 `#4A6FA5` |
| 底色 | 浅 `#F0EEE8`（纸）/ 深 `#121519`（蓝图）；正文墨色 `#1C1F24` / `#E9E7E2` |
| 字体 | 系统字体栈：Segoe UI Variable + 微软雅黑 UI（Win）、SF + 苹方（mac/iOS）、Roboto + Noto Sans CJK（Android）；时间码用等宽 |
| 打包字体 | 本轮不打包；OFL 候选、许可与体积预算见 §3.5（reserved） |
| 动效 | 4 档时长 0 / 120 / 180 / 280ms，只动 `transform`/`opacity`；`reduceMotion` 时位移类归零 |
| 形状 | 2px 圆角、1px 线、无模糊硬边阴影；不用玻璃拟态、霓虹、渐变 |

## 1. 设计概念与原则

### 1.1 概念

构成主义给**平面与对角线的秩序**：大色块、明确层级、克制的装饰。航天线稿给**度量的语言**：轨道弧、十字准星、刻度、等宽数字。两者合成一句可执行的规则——**界面是图纸，信号色只标"此刻正在发生的事"**。

### 1.2 原则（按优先级）

1. **好用压倒一切**。每个露出的功能真实闭环，鼠标 / 键盘 / 触摸都能到达；视觉不与操作抢注意力。判据：任何操作 ≤ 2 次点击或按键可达；关键功能不只藏在悬停 / 长按里。
2. **丰富而不极简**。入口齐全（曲库 / 专辑 / 歌手 / 文件夹 / 收藏 / 歌单 / 历史 / 电台 / 搜索 / 队列 / 扫描 / 设置），靠分组、线框与等宽标注维持秩序，而不是删功能。
3. **平面，不用材质**。层级靠明度差 + 1px 线；不用渐变、玻璃、模糊、发光、Mica / Acrylic、`backdrop-filter`。这既是风格也是性能预算（GPU 零持续负载）。
4. **线稿只做"身份与状态"**。占位图、空状态、进度刻度、时间码、离线标记用线稿；列表、封面、歌词等"内容"上不叠装饰。
5. **低至中饱和，一个强调色**。中性色 OKLCH 彩度 ≤ 0.015；强调色面积 ≤ 视口 10%；封面是唯一允许高饱和的元素。
6. **诚实**。不画没有数据的频谱 / 波形，不做假进度；离线 / 缺失 / 不可读如实标注，且不只靠颜色。
7. **安静**。没有播放或操作时界面零动画；动效只解释"什么变了"。

### 1.3 图形词汇表

| 元素 | 用法 | 规格 |
|---|---|---|
| 轨道弧 | 占位图主形、空状态、封面加载中 | 圆心固定；半径取边长的 1/4、1/3、2/5；实线 = 轨道，虚线 `2 3` = 投影 |
| 十字准星 | 图块角标、对齐标记 | 6px，1px；每块 ≤ 1 个，固定在左上或右下 |
| 刻度尺 | 进度条下沿、时长标尺 | 间距 8px，高 4px |
| 45° 斜带 | 占位图、空状态构成 | 宽度取边长的 1/5、1/12 |
| 网格 | 占位图 | 120px 块用 30px 间距，不透明度 ≤ 45% |
| 2px 墨线 | 分区标题下划线、当前行左标 | 每屏 ≤ 3 处 |

### 1.4 明确不做

霓虹 / 发光、大面积渐变、玻璃拟态与背景模糊、圆润卡通图标、emoji 当图标、装饰性粒子或星空背景、阴影堆叠、> 6px 圆角、动画背景。

## 2. 颜色

### 2.1 平面层级与中性色

| token | 浅色 | 深色 | 用途 |
|---|---|---|---|
| `bg.canvas` | `#F0EEE8` | `#121519` | 窗口底、侧栏 |
| `bg.surface` | `#FAF9F6` | `#1B1F24` | 主列表、面板 |
| `bg.elevated` | `#FFFFFF` | `#23282E` | 菜单、对话框、Toast |
| `bg.sunken` | `#E8E4DC` | `#0E1114` | 输入框、表头、进度槽 |
| `ink.primary` | `#1C1F24` | `#E9E7E2` | 标题、曲目名 |
| `ink.secondary` | `#4F555D` | `#AEB2B8` | 歌手、专辑、说明 |
| `ink.tertiary` | `#60666E` | `#8B9097` | 次要列、标注、离线行 |
| `ink.disabled` | `#8B9097` | `#6C727A` | 禁用 |
| `ink.onAccent` | `#121519` | `#121519` | 强调色平面上的文字 / 图标 |
| `line.hairline` | `#DBD7CF` | `#2A2F36` | 分隔线（装饰性） |
| `line.strong` | `#B7B2A8` | `#3B4149` | 面板边、线稿 |
| `line.control` | `#858179` | `#70767E` | 控件边框（≥ 3:1） |
| `overlay.scrim` | `rgba(28,31,36,.40)` | `rgba(6,8,10,.64)` | 对话框遮罩 |
| `state.hover` / `pressed` | `rgba(28,31,36,.05/.09)` | `rgba(255,255,255,.05/.09)` | 行悬停 / 按下 |

平面规则：相邻平面明度比 ≥ 1.05（实测 surface/canvas 1.10–1.11、elevated/surface 1.05–1.12、sunken/surface 1.14–1.20）；不用阴影区分平面。深色不是反相：底色带蓝调，文字用暖白，降低眩光。

### 2.2 强调色

| 预设 | 值 | 浅色 `text` | 深色 `text` | `on`（平面上的文字色） | 浅 `soft` | 深 `soft` |
|---|---|---|---|---|---|---|
| 信号橙（默认） | `#C26B4E` | `#9E4A2E` | `#D67D60` | `#121519` | `#F2E5DE` | `#322A2A` |
| 轨道青 | `#3F7F86` | `#296A71` | `#5E9DA5` | `#FFFFFF` | `#E0E8E6` | `#202C32` |
| 星图蓝 | `#4A6FA5` | `#3C6095` | `#6C93CC` | `#FFFFFF` | `#E1E6EB` | `#222A36` |

- `accent.base`（后端存的值）：进度条、播放键、当前行 3px 左标、激活图标等**非文字**用途。
- `accent.text`：链接与强调文字（≥ 4.5:1）。浅色下**不能**直接用 `#C26B4E` 排文字（对 canvas 仅 3.29:1）。
- `accent.on`：写在强调色平面上的文字，取 `#FFFFFF` / `#121519` 中对比度更高者。默认橙色配**深墨字**（4.80:1），青 / 蓝配白字。
- `accent.soft`：base 14% 叠在 surface 上，作选中行底色；选中行文字用 `ink.primary`，不用 accent。另有 `softCanvas`（叠在 canvas 上，见 `tokens.json`）。
- 三个预设以外的任何 `#RRGGBB` 都用 §9.2 的 `deriveAccent()` 现算，保证 `text` / `on` 达标。

### 2.3 语义色

| token | 浅色 | 深色 | 浅 soft | 深 soft | 典型来源 |
|---|---|---|---|---|---|
| `success` | `#35704E` | `#62A57F` | `#DEE6DE` | `#253231` | 扫描完成、离线恢复 |
| `warn` | `#865C0A` | `#D2A24C` | `#EAE3D5` | `#35312A` | 自动跳过、暂时离线 |
| `danger` | `#B03C36` | `#D9736A` | `#F0DFDB` | `#362B2E` | 解码失败、文件缺失、存储错误 |
| `info` | `#436786` | `#6F9CBF` | `#E0E5E6` | `#27313A` | 扫描进行中、普通通知 |

规则：语义色**不随强调色变化**；任何语义状态 = 颜色 + 图标 + 文字（色觉障碍可辨）；`danger` 与默认强调色同色系，靠图标与文字区分（danger 更深更红）；`notice.level` 未知值按 `info` 处理。

### 2.4 对比度实测（WCAG 2.x；取各平面最差值）

| 前景 | 浅色 | 深色 | 门槛 |
|---|---|---|---|
| `ink.primary` | 13.03 | 12.01 | 4.5 |
| `ink.secondary` | 5.94 | 6.97 | 4.5 |
| `ink.tertiary` | 4.57 | 4.62 | 4.5 |
| `ink.disabled` | 3.05 | 3.06 | 3（WCAG 对禁用项豁免；仅保证 surface / elevated） |
| `semantic.*` | 4.63–4.70 | 4.67–6.37 | 4.5 |
| `accent.text` | 4.51 | 4.64 | 4.5 |
| `accent.base`（非文字） | 3.01 | 3.89 | 3 |
| `line.control` | 3.06 | 3.24 | 3 |
| `accent.on` on `accent.fill` | 4.80 | 4.80 | 4.5 |

`line.hairline` / `line.strong` 是装饰线，不承担状态（1.2–2.0:1）。复跑：`python docs/design/verify_tokens.py`（36 组全部达标）。改色后必须重跑。

### 2.5 用色纪律

- 强调色面积 ≤ 视口 10%，只做"信号"，不铺满面板。
- 不用强调色给整行文字着色；当前播放行 = `accent.soft` 底 + 3px `accent.base` 左标 + 播放指示图标。
- 封面原样显示（`object-fit: cover`，2px 圆角），不叠渐变 / 文字；白底封面加 1px `line.hairline` 内描边。

## 3. 字体与排版

### 3.1 字体栈（本轮不打包字体）

| 场景 | `font-family` |
|---|---|
| 桌面正文（≤ 18px） | `"Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", "Microsoft YaHei", "PingFang SC", "Noto Sans SC", "Noto Sans CJK SC", system-ui, sans-serif` |
| 桌面标题（≥ 20px） | 同上，首项换 `"Segoe UI Variable Display"` |
| macOS | `-apple-system, BlinkMacSystemFont, "PingFang SC", "Helvetica Neue", "Noto Sans SC", system-ui, sans-serif` |
| 等宽（时间码 / 技术数据） | `"Cascadia Mono", "SF Mono", ui-monospace, Menlo, Consolas, "Noto Sans Mono CJK SC", "Noto Sans Mono", monospace` |
| Android（Flutter） | 不显式设置（Roboto；中文回退 Noto Sans CJK SC）；等宽 `monospace` |
| iOS（Flutter） | 不显式设置（SF；中文回退 PingFang SC）；等宽 `Menlo` |

理由：零下载、零启动开销、零许可负担，系统更新即升级。风格识别度由平面、线稿与等宽时间码承担，不依赖特殊字体。

### 3.2 字号阶梯

rem 以 16px 为基准；用 rem 以跟随系统文字缩放。

| token | rem / px | 行高 | 字重 | 用途 |
|---|---|---|---|---|
| `display` | 1.75 / 28 | 36 | 600 | 展开播放页大标题、空状态标题（少用） |
| `title` | 1.25 / 20 | 28 | 600 | 专辑 / 歌单 / 歌手页标题、对话框标题 |
| `heading` | 1.0 / 16 | 24 | 600 | 分区标题、设置分组 |
| `bodyLg` | 1.0 / 16 | 26 | 400 | 歌词、设置说明、手机端正文 |
| `body` | 0.875 / 14 | 22 | 400 | 桌面列表行、默认界面文字 |
| `caption` | 0.75 / 12 | 18 | 400 | 次要信息、标签（中文下限） |
| `label` | 0.6875 / 11 | 16 | 500 | 仅拉丁 / 数字的线稿标注与表头，**不排中文** |
| `mono` | 0.8125 / 13 | 20 | 400 | 时间码、时长、码率、采样率、路径 |
| `monoSm` | 0.75 / 12 | 16 | 400 | 格式徽标、小号技术标注 |

手机端：列表标题 16/22，次要信息 14/20，最小 12px。

### 3.3 数字与时间码

- 所有时长 / 位置 / 计数用 `font-variant-numeric: tabular-nums`；时间码用等宽字体、右对齐、固定宽度容器（`mm:ss` ≥ 5ch，`h:mm:ss` ≥ 7ch），播放中数字跳动不引起布局抖动。
- 位置以 `playback.progress.positionMs` 为准（≈ 4 Hz）。进度条可用 rAF 在两次事件之间做线性插值（仅显示平滑，每次事件校正），**不用本地独立计时器推进假进度**；时间码文本每秒最多更新 1 次。
- 格式 `mm:ss`，≥ 1 小时 `h:mm:ss`；未知时长显示 `--:--`，不显示 `00:00`。

### 3.4 中文排版密度

- 行高 1.5–1.7（body 14/22、bodyLg 16/26）：中文没有升降部，行高比拉丁更松才不挤。
- 中文最小 12px；11px 只给拉丁 / 数字。
- 层级只用 400 ↔ 600：Windows 微软雅黑会把 500 回落成 400。500 仅用于 `label`（等宽拉丁）。
- 中文正文不加字距；仅等宽拉丁大写标注 `+0.04em`。
- 行宽：歌词 20–34 字 / 行，说明 ≤ 40 字 / 行；长歌名单行省略，悬停 / 长按与详情面板给完整值。
- `<html lang="zh-CN">` 固定（与 `UiSettings.language` 一致），保证简体字形。

### 3.5 可选打包字体（reserved，本轮不打包）

| 候选 | 许可 | 用途 | 体积估算（woff2，待第 4 轮实测） |
|---|---|---|---|
| Space Grotesk | SIL OFL 1.1（上游许可文本未见保留字体名声明） | 拉丁标题 / 界面 | 拉丁子集每字重约 15–20KB；可变字体约 35–45KB |
| IBM Plex Sans / Mono | SIL OFL 1.1，**保留字体名 "Plex"** | 拉丁界面 + 等宽 | 每字重约 20–30KB |
| JetBrains Mono | SIL OFL 1.1 | 时间码 | 每字重约 20–30KB |
| Noto Sans SC（思源黑体） | SIL OFL 1.1（上游 LICENSE 声明保留字体名 "Source"） | 中文字形统一 | GB2312 一级 3755 字 + 标点：每字重约 1.0–1.6MB；全套约 8–10MB / 字重 |

- OFL 1.1 允许随软件打包、嵌入、再分发（不得单独售卖字体）；必须随包附带版权与许可文本。
- **子集化属于"修改版本"**：声明了保留字体名的字体（IBM Plex 的 "Plex"、思源 / Noto CJK 的 "Source"），再分发子集时不得沿用该名称（改名或取得授权）。打包前以随字体分发的 LICENSE 为准逐个复核，并登记到 `docs/licenses/third-party.md`。
- 预算：拉丁 + 等宽全部字重 ≤ 300KB；中文 2 个字重（400 / 600）≤ 3.5MB；安装包增量 ≤ 4MB。超预算、或首屏字体就绪 > 50ms、或需要阻塞首屏等字体 → 不打包。
- 中文子集只含常用字，生僻字回退到系统字体，同一行内字形风格会不一致；歌名生僻字多时优先不打包中文字体。
- 移动端不打包字体。
- 来源（打包前复核许可文本）：[IBM Plex](https://github.com/IBM/plex)、[Noto CJK](https://github.com/notofonts/noto-cjk)、[Space Grotesk](https://github.com/floriankarsten/space-grotesk)、[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono)。

### 3.6 字体加载纪律

系统字体栈没有加载过程。若将来打包：`font-display: optional`（首屏不等待）、只预加载正文一个字重、字体放本地资源；启动预算（热启动 p95 ≤ 1.5s）不允许被字体阻塞。

## 4. 间距、尺寸、圆角、描边、阴影、层级

| 组 | token → 值 |
|---|---|
| 间距（4px 网格） | `none 0 · hair 2 · xs 4 · sm 8 · md 12 · lg 16 · xl 20 · 2xl 24 · 3xl 32 · 4xl 40 · 5xl 48 · 6xl 64` |
| 行高 | `row.compact 32 · row.default 36 · row.comfortable 40 · row.mobile 56` |
| 控件 | `control.sm 28 · md 32 · lg 40 · touch 44 · touchLg 48`；桌面命中区 ≥ 28，触摸 ≥ 44 |
| 图标 | `16 / 20 / 24` |
| 封面 | `row 40 · queue 56 · card 120 · grid 160 · hero 320` |
| 结构 | `titlebar 40 · sidebarRail 56 · sidebar 200 · sidebarWide 240 · nowPlayingBar 72 · queueDrawer 320 · miniPlayer 56 · tabBar 56` |
| 圆角 | `none 0 · sm 2 · md 4 · lg 6 · full 9999`（默认 sm；仅滑块拇指 / 迷你播放键用 full） |
| 描边 | `hairline 1px line.hairline · strong 1px line.strong · rule 2px ink.primary · focus 2px accent.text + 2px offset`；不用 0.5px |
| 阴影 | `e0 / e1 none · e2 2px 2px 0 rgba(ink,.14) · e3 4px 4px 0 rgba(ink,.18)`（深色用 `rgba(0,0,0,.50/.60)`）；无模糊；只给菜单 / 对话框 / Toast |
| z | `sticky 10 · miniPlayer 20 · drawer 30 · popover 40 · dialog 50 · toast 60 · tooltip 70` |

## 5. 动效与 `reduceMotion`

| token | 值 | 用途 |
|---|---|---|
| `duration.instant` | 0ms | 播放 / 暂停图标切换、选中态 |
| `duration.fast` | 120ms | 悬停、按下、焦点环、Tooltip |
| `duration.base` | 180ms | 抽屉 / 面板滑入、菜单展开、行展开 |
| `duration.slow` | 280ms | 迷你播放条 → 展开播放页、封面切换 |
| `easing.standard` | `cubic-bezier(0.2, 0, 0, 1)` | 全部进入 / 退出；进度条用 linear |
| `ambient.orbit` | 12s linear infinite | 仅空状态 / 占位图的轨道旋转 |

规则：

- 只动画 `transform` / `opacity`；不做 width / height / top / left 动画；不设 `will-change`；无弹簧 / 回弹。
- 一次交互最多一个动效；播放不触发界面动画（播放指示除外）。
- 窗口不可见 / 最小化时停止全部动画（空闲 GPU 零负载）。
- 进度条位置变化用 `transform: translateX`，不重排。
- **`reduceMotion` 生效时**：位移 / 缩放 / 旋转类动效时长 = 0（直接到位）；只保留 ≤ 80ms 的不透明度切换；轨道旋转停在固定帧；播放指示静止；封面切换瞬时；歌词滚动改为跳转。生效值 = `settings.ui.reduceMotion || 系统 prefers-reduced-motion`（前端取或，不回写后端）。

## 6. 图标、线稿、占位图与播放可视化

### 6.1 图标

- 24×24 网格、1.5px 描边（16px 图标 1.25px）、圆端点圆角连接、线性无填充；笔画间最小间隙 2px；像素对齐。
- 状态：默认线性 → 选中 / 激活用**同形填充版**（收藏、播放键、当前视图）。不引入第三套风格，不混用彩色图标，不用 emoji / 位图。
- 颜色跟随文字色；激活态用 `accent.text` / `accent.base`。
- 采用外部图标集时须风格统一、许可可再分发，并登记到 `docs/licenses/third-party.md`。

### 6.2 线稿（schematic）规则

- 1px、`line.strong`、butt 端点；虚线 `2 3` 只用于轨道 / 投影线；十字准星 6px；刻度间距 8px。
- 几何只用圆、弧、45° 斜线、正交线，不出现有机曲线。
- 每块图 ≤ 4 个线稿元素；颜色跟随主题，不写死；不用滤镜 / 模糊。
- 矢量绘制（SVG / Canvas Path），不依赖位图，缩放不发虚。

### 6.3 封面 / 专辑占位图

- 触发：没有封面（`cover` 为空）、加载中或加载失败。
- 身份：由 `album.id`（曲目用 `track.id`）哈希 → 选 6 色板之一 + 3 种构成之一（A 轨道弧 / B 斜杠 / C 网格）。**同一实体永远得到同一块图**，不随时间与主题变化。
- 色板：6 个低彩度基色——轨道青 `#4E8F93`、星图蓝 `#5B79AE`、苔绿 `#6F9A72`、沙金 `#B9995A`、岩玫瑰 `#B47C84`、雾紫 `#8A7BB0`。`bg` = 基色 18%（浅）/ 22%（深）叠在 surface 上；`line` = 基色向远离底色方向调至 ≥ 3:1；`disc` = 基色 62%（浅）/ 55%（深）叠在 bg 上。完整 hex 见 `tokens.json` 的 `plate`。
- 尺寸简化：≥ 120px 用完整构成；≤ 64px 保留 ≤ 3 个元素；≤ 40px 保留 ≤ 2 个元素且线宽 1.25px。预览见 `placeholder-concept.svg`。
- 不用强调色（避免与"当前 / 选中"信号混淆），不显示文字，不做加载动画。
- 有封面时：按显示尺寸解码（缩略图缓存）、懒加载；不放大超过源分辨率；失败回退到占位图。

### 6.4 播放相关可视化（预算与诚实性）

- 本轮后端 `fft_analysis = false`：**不画频谱 / 波形**。进度条是"刻度尺"：1px `line.strong` 轨道 + 8px 间距刻度 + `accent.base` 已播段 + 2px 拇指。
- 播放指示（列表当前行）：3 根竖条，周期 1.2s 错峰 `scaleY`（仅 compositor），面积 ≤ 12×12px。它是状态指示，不是数据分析；暂停时静止。
- 真波形 / 均衡器（第 2 轮后端就绪后，reserved）：波形为每首预计算的峰值包络，一次性画到 canvas，播放头只做 `translateX`；均衡器是 10 段折线编辑器（拖动时才重绘），不是实时跳动柱。
- 任何播放可视化在 `reduceMotion` 或窗口不可见时静止。

## 7. 密度：5 万首曲库

- 虚拟列表：只渲染可见行 + 上下各约 10 行；固定行高（默认 36px）使滚动与定位 O(1)；按页拉取（`limit` 默认 200）并做窗口缓存；滚动 60fps，内存不随曲库增长。
- 曲目表默认列：`播放指示 16 | # 40 | 标题 flex | 歌手 20% | 专辑 20% | 时长 72（右，等宽）| 收藏 28 | 更多 28`。**默认不放封面列**（5 万行图片解码 / IO 不划算；封面出现在专辑网格与播放条），列可配置。
- 行内操作：悬停或键盘聚焦时才显示；每行常驻元素 ≤ 2 个。
- 表头吸顶；点击表头 → `view.set {sort, order}`。排序 / 筛选以 `AppState.view` 为准，前端不做本地排序。
- 状态呈现：离线 / 缺失 / 不可读行 = `ink.tertiary` 文字 + 行尾状态标签（图标 + "离线" / "缺失" / "不可读"），不加删除线、不隐藏（`includeUnavailable` 默认 true）；点击仍可尝试播放，并按后端错误提示原因（`availabilityReason`）。
- 格式 / 码率 / 采样率等技术列只出现在详情面板与展开行。
- 键盘：↑ ↓ Home End PgUp PgDn 移动、Enter 播放、Space 播放 / 暂停、Ctrl+F 或 `/` 搜索、Delete 移出队列、Ctrl+Z 撤销队列操作、Esc 关闭浮层。
- 歌手 / 专辑列表右侧 A–Z + 拼音首字母快速索引（后端已有 `*_initials` 列）—— reserved，第 4–5 轮纯前端。
- `state.changed` 携带全量队列（上限 100,000 条）：队列与列表必须虚拟化，并按 `queue.revision` / `uid` 增量渲染，禁止整表重绘。

## 8. 断点、信息架构与线框（第 4–5 轮）

### 8.1 断点

| 形态 | 宽度 | 布局 |
|---|---|---|
| 手机 | 360–599 | 单栏 + 底部标签 + 迷你播放条 |
| 平板 | 600–959 | 单栏 + 侧栏图标轨 56px + 底部播放条 |
| 桌面 S | 720–959（最小窗口 720×480，硬下限 640×400） | 侧栏图标轨 56px；列表列：标题 / 歌手 / 时长 |
| 桌面 M | 960–1279 | 侧栏 200px；列表列：标题 / 歌手 / 专辑 / 时长；队列抽屉覆盖式 320px |
| 桌面 L | ≥ 1280 | 侧栏 240px + 队列抽屉常驻 320px |

高度：桌面底部播放条固定 72px；窗口高度 < 560px 时隐藏播放条封面。

### 8.2 桌面线框

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ [搜索：曲目 / 歌手 / 专辑 / 拼音首字母            Ctrl+F]        扫描    设置  │ 40
├────────────┬───────────────────────────────────────────────┬─────────────────┤
│ 曲库        │ 全部曲目 · 50,128 首 · 312 小时                │ 队列        [×] │
│  全部曲目   │ [播放全部] [随机] [加入队列]          [列]    │ ─────────────── │
│  专辑       │ ───────────────────────────────────────────── │ 正在播放         │
│  歌手       │ #   标题          歌手        专辑      时长   │  > 星尘漫游      │
│  文件夹     │ >   星尘漫游      林深; 苏晚  轨道之外  03:45  │ 接下来 · 12     │
│  收藏       │     低轨回声      海岸线      巡天      04:12  │    低轨回声      │
│ 歌单        │     Orbital Drift Nova Kin   Signals   05:30  │    …            │
│  历史       │     （虚拟列表 · 行高 36）                     │ [清空] [撤销]   │
│  电台       │                                               │                 │
├────────────┴───────────────────────────────────────────────┴─────────────────┤
│ [封面] 星尘漫游 · 林深; 苏晚    |◀  ▶  ▶|   01:23 ━━━━●────────── 04:56       │
│                                        顺序   音量 ━━●━ 80%   歌词   队列     │ 72
└──────────────────────────────────────────────────────────────────────────────┘
```

- 窗口装饰：第 4 轮默认用系统原生标题栏（零风险、零成本）；把搜索框放进 40px 自定义标题栏（标题按钮 46×32）为 reserved。
- 桌面迷你播放器（reserved，第 4 轮可选）：280×72 无边框小窗，仅 48px 封面 + 标题 + 播放 / 下一首 + 2px 进度线；尺寸固定、无动画。

### 8.3 手机线框

```
┌──────────────────────────────┐
│ 曲库                   搜索 … │ 56
│ ┌─────┬─────┬─────┬─────┐   │
│ │专辑 │歌手 │文件夹│收藏 │   │  快捷入口（平面卡片）
│ └─────┴─────┴─────┴─────┘   │
│ 最近添加                      │
│  星尘漫游             03:45 … │  行高 56
│  低轨回声             04:12 … │
│  …                           │
│ ┌──────────────────────────┐ │
│ │━━━━━━━━━━━━━━━━━━━━━━━━━━│ │  进度线 2px（accent.base）
│ │[封面] 星尘漫游      ‖   ▶| │ │  迷你播放条 56
│ └──────────────────────────┘ │
│  曲库   搜索   队列   歌单   设置 │  标签栏 56 + 安全区
└──────────────────────────────┘
```

- 点迷你播放条 → 全屏播放页（封面 / 标题 / 刻度进度 / 播控 / 歌词入口 / 队列入口），下滑收起。
- 标签栏 4–5 项，图标 + 文字；当前项用 `accent.text` + 2px 顶线标记。
- 长按行 → 底部动作面板（播放下一首 / 加入队列 / 收藏 / 加入歌单 / 详情）；**每个动作在行尾菜单里也有**。
- 安全区用 `env(safe-area-inset-*)`；触控目标 ≥ 44×44。

### 8.4 导航项 ↔ 后端方法

| 导航 | 主要方法 | 备注 |
|---|---|---|
| 全部曲目 | `library.listTracks` + `view.set` | 虚拟列表 |
| 专辑 / 歌手 | `library.listAlbums` / `getAlbum`；`library.listArtists` / `getArtist` | 网格 / 列表 |
| 文件夹 | `library.listRoots` + `library.listTracks{filter.folderId}` | **v1 契约没有子目录列表方法**；子目录树需后端补 `library.listFolders`（reserved，只加不破） |
| 收藏 | `favorites.list` / `favorites.toggle` | |
| 歌单 | `playlist.*` | |
| 历史 | `history.list` / `history.clear` | |
| 电台 | `radio.start{kind, seedId}` | 入口：侧栏（曲库 / 收藏）+ 歌手 / 专辑 / 流派页 |
| 搜索 | `library.search` | 拼音全拼 / 首字母；即搜即显 |
| 队列 | `queue.*` | 抽屉；清空 / 删除后 Toast 带"撤销"（`queue.undo`） |
| 扫描 | `library.scan` / `scanStatus` / `cancelScan` / `addRoot` / `removeRoot` | 标题栏 2px 进度线 + 等宽计数 |
| 歌词 | `library.getLyrics` | 契约已支持，第 4 轮可选；当前行加粗变色，不缩放 |
| 详情 | `library.getTrack` | 路径、格式、码率、采样率、`tagEncoding`、播放统计 |
| 设置 | `settings.get` / `update`、`ui.setTheme`、`cache.stats` / `clear` | 外观（主题 / 强调色 / 减少动效 / 语言）、曲库（授权目录、扫描、编码探测、封面缓存、自动跳过上限）、存储（缓存上限、清理）、关于（`app.getInfo` / `app.getCapabilities`） |

### 8.5 后端事件 → 界面反馈

| 事件 | 界面 |
|---|---|
| `state.changed` | 整体替换前端状态（不保留第二份）；队列 / 列表按 revision 增量渲染 |
| `playback.progress` | 进度条 + 时间码（§3.3） |
| `playback.error` | `autoSkipped` → warn Toast"已自动跳过《X》"；否则 danger Toast / 横幅（`track_unavailable` / `decode_failed` / `audio_device_unavailable`） |
| `scan.progress` / `scan.completed` | 标题栏进度线 + "已扫 n/N · 新增 a · 离线 o"；完成 Toast（success / warn） |
| `library.changed` | 重新拉取当前视图数据，保持滚动位置 |
| `notice` | Toast；`level` → info / success / warn / danger，未知按 info |

Toast 规则：桌面在右下角（播放条上方），手机在顶部安全区下；info / success 4s，warn 6s，danger 不自动消失；最多叠 3 条；不遮挡播控。错误通则：`retryable = true` 给"重试"；`audio_device_unavailable` 用播放条内常驻提示而非自动消失的 Toast；文案中文，说明"发生了什么 + 能做什么"。

## 9. 与后端 `UiSettings` 的映射

### 9.1 字段映射

| 后端字段（`AppSettings.ui`） | 取值 | 前端 token | 解析规则 |
|---|---|---|---|
| `theme` | `system`（默认）/ `light` / `dark` | `color.light.*` / `color.dark.*` | `system` 读系统深浅色偏好（WebView2 `prefers-color-scheme`；Flutter `PlatformDispatcher.platformBrightness`），在根节点设 `data-theme`；监听变化实时切换，不重载 |
| `accent` | `#RRGGBB`，默认 `#C26B4E` | `accent.base / text / fill / on / soft / softCanvas` | 写入前前端先校验 `^#[0-9A-Fa-f]{6}$`（后端同样校验，非法 → `invalid_params`）；读到非法值回退默认色并提示 |
| `reduceMotion` | `bool`，默认 `false` | `motion.*` | 生效值 = `reduceMotion || 系统 prefers-reduced-motion`；根节点 `data-motion="reduced"` |
| `language` | `"zh-CN"` | 字体栈不变；`<html lang>` | 本轮只有 zh-CN。reserved：多语言时按语言切换 `lang` 与 CJK 字形（简 / 繁 / 日） |

写入统一走 `ui.setTheme {mode, accent?, reduceMotion?}`（或 `settings.update {patch:{ui}}`），不在前端另存主题状态。§2.2 的三个预设只是 `accent` 字段的候选值，设置页做成色块选择，**不需要后端改动**。

### 9.2 强调色派生（参考实现，第 4 轮直接采用）

```js
// deriveAccent('#C26B4E', 'light' | 'dark', {canvas, surface, elevated, sunken})
// → { base, text, fill, on, soft, softCanvas }
//    text 对全部平面与 soft ≥ 4.5:1；on 对 fill ≥ 4.5:1
const s2l = c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
const l2s = c => c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055;
const hex2rgb = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255);
const rgb2hex = r => '#' + r.map(v => Math.round(Math.min(1, Math.max(0, v)) * 255)
  .toString(16).padStart(2, '0')).join('').toUpperCase();
const lum = h => { const [r, g, b] = hex2rgb(h).map(s2l); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const contrast = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
const blend = (fg, bg, a) => { const f = hex2rgb(fg), g = hex2rgb(bg); return rgb2hex(f.map((v, i) => v * a + g[i] * (1 - a))); };
function toOklab([r, g, b]) {
  r = s2l(r); g = s2l(g); b = s2l(b);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
          1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
          0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s];
}
function fromOklab([L, a, b]) {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3;
  return [l2s(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
          l2s(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
          l2s(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s)];
}
const ON = ['#FFFFFF', '#121519'];
const pickOn = f => contrast(f, ON[0]) >= contrast(f, ON[1]) ? ON[0] : ON[1];
function shift(hex, refs, need, dir) {
  const lab = toOklab(hex2rgb(hex));
  let out = hex;
  for (let i = 0; i < 100 && Math.min(...refs.map(r => contrast(out, r))) < need; i++) {
    lab[0] += dir * 0.01;                      // OKLab 明度步进，保持色相与彩度
    out = rgb2hex(fromOklab(lab));
  }
  return out;
}
export function deriveAccent(hex, theme, planes) {
  const dir = theme === 'light' ? -1 : 1;      // 浅色压暗、深色提亮
  const soft = blend(hex, planes.surface, 0.14), softCanvas = blend(hex, planes.canvas, 0.14);
  const refs = [planes.canvas, planes.surface, planes.elevated, planes.sunken, soft, softCanvas];
  const text = shift(hex, refs, 4.5, dir);
  const lab = toOklab(hex2rgb(hex));
  let fill = hex, on = pickOn(fill);
  for (let i = 0; i < 100 && Math.max(contrast(fill, ON[0]), contrast(fill, ON[1])) < 4.5; i++) {
    lab[0] += dir * 0.01; fill = rgb2hex(fromOklab(lab)); on = pickOn(fill);
  }
  return { base: hex.toUpperCase(), text, fill, on, soft, softCanvas };
}
```

已验证：三个预设 × 浅 / 深 的输出与 `tokens.json` 完全一致；20,000 个随机 `#RRGGBB` × 2 主题全部满足 `text` ≥ 4.5、`on` 对 `fill` ≥ 4.5。

### 9.3 未来主题变体（reserved，契约外）

以下都**不在 v1 契约**里，未实现前不得对外承诺：

- 独立主题包（如"蓝图 / 夜航"两套色板）、每主题独立强调色、背景图、字号缩放、界面密度偏好 → 需要后端在 `UiSettings` 增加字段（只加不破）。
- 纯展示类偏好（列表密度、列配置、侧栏折叠）可先存在前端本地（localStorage / SharedPreferences），不进入权威状态。

## 10. 现在预留 vs 以后实现

| 项 | 状态 | 依据 / 责任轮次 |
|---|---|---|
| 本文件、`tokens.json`、`placeholder-concept.svg`、`verify_tokens.py` | 预留（本轮交付的文档 / 资源） | 第 4 轮消费 |
| `theme` / `accent` / `reduceMotion` / `language` | 契约已冻结（`aero-core::state::UiSettings`） | 第 4 轮实现 |
| 强调色预设 3 个 | 仅 `accent` 字段取值，无需后端改动 | 第 4 轮 |
| 色板、语义色、字号、间距、圆角、动效、图标 / 线稿规格、占位图 | 本文定义 | 第 4 轮（桌面）/ 第 5 轮（移动） |
| 歌词面板 | 契约已支持 `library.getLyrics` | 第 4 轮可选 |
| 拼音首字母快速索引 | 后端已有 `*_initials` 列 | 第 4–5 轮，纯前端 |
| 子目录文件夹树 | 契约缺 `library.listFolders` | 建议第 2 轮补（只加不破） |
| 频谱 / 真波形 | 后端 `fft_analysis = false` | 第 2 轮 DSP 之后 |
| 均衡器界面 | 后端 `equalizer = false` | 第 2 轮之后 |
| 系统媒体控件（SMTC）封面 / 播控 | `system_media_controls = false`，桥接点已留 | 第 2 轮 |
| 桌面迷你播放器、自定义标题栏 | 纯前端 | reserved |
| 打包字体 | 本轮不打包 | §3.5 预算与许可复核之后 |
| 主题变体 / 密度 / 字号偏好 | 契约外 | reserved |

## 11. 第 4–5 轮前端检查清单

- [ ] `tokens.json` 是唯一色值 / 尺寸来源：代码里不出现裸 hex；桌面生成 CSS 变量，移动端生成 `ThemeExtension`。
- [ ] 改色后重跑 `verify_tokens.py`，§2.4 全部达标。
- [ ] `deriveAccent()` 落地并有单测：3 个预设 + 100 个随机色，`text` / `on` 均 ≥ 4.5。
- [ ] 全部文字用 rem；系统缩放 100 / 125 / 150 / 200% 不裁切、不重叠。
- [ ] 时间码等宽 + tabular-nums + 固定宽度；播放中无布局抖动。
- [ ] 5 万行虚拟列表：滚动 60fps、内存平稳；`state.changed` 不触发整表重绘。
- [ ] 全流程键盘可达；焦点环 2px `accent.text` 始终可见。
- [ ] 状态不只靠颜色（图标 + 文字）；离线 / 缺失 / 不可读可辨。
- [ ] `reduceMotion`：位移类动效 0ms、轨道静止；窗口隐藏时无动画。
- [ ] 空闲时 CPU / GPU 无持续负载（与后端基线一起实测）。
- [ ] 占位图由 id 决定、矢量、按尺寸简化，不依赖网络。
- [ ] 每个后端错误码都有中文文案与出路（重试 / 撤销 / 查看原因）。
- [ ] 手机端触控目标 ≥ 44、安全区处理；关键操作不只靠长按 / 滑动。

## 12. 不要做（Don't）

- 不要霓虹、发光、玻璃拟态、背景模糊、Mica / Acrylic、`backdrop-filter`、大面积渐变、星空粒子。
- 不要用强调色铺大面积或排正文；浅色下 `#C26B4E` 文字对比度只有 3.29:1。
- 不要只靠颜色表达状态；不要把语义色当强调色用。
- 不要用 500 / 550 字重做中文层级；中文不小于 12px；不用 11px 排中文；不给中文正文加字距。
- 不要画没有数据的频谱 / 波形；不要用本地计时器推进假进度。
- 不要在列表里放封面列或常驻按钮；不要给 5 万行做整表重绘。
- 不要用 emoji / 位图图标；不要混用两套线宽；不要给图标加彩色填充（激活态除外）。
- 不要做 layout 动画（width / height / top / left）；不要弹簧 / 回弹；不要 `will-change`。
- 不要在前端保留第二份队列 / 播放 / 排序状态；不要用本地排序覆盖 `AppState.view`。
- 不要把离线曲目显示为"已删除"或隐藏；不要用删除线。
- 不要默认打包字体；不要让字体阻塞首屏。
- 不要把手机端关键操作只藏进长按 / 滑动；不要做 hover-only 功能。
- 不要为装饰效果牺牲启动时间、帧率或空闲能效。

## 附录 A：`tokens.json` 结构

```
meta                      版本、命名规则（group.name → --aero-<group>-<name>）
color.light / color.dark  bg · ink · line · accent · semantic · semanticSoft · overlay · state
accentPresets[]           3 个预设及派生结果（light / dark）
plate.light / plate.dark  6 个占位图色板（base / bg / line / disc）
font · space · size · radius · border · shadow · motion · z · breakpoint · icon · lineArt
```

单位：颜色为 sRGB hex；尺寸为 CSS px（Flutter 端当作 dp）。`verify_tokens.py` 只用标准库，读取同目录 `tokens.json`。

## 附录 B：`placeholder-concept.svg`

960×400 概念预览：三种构成（轨道弧 / 斜杠 / 网格）× 三个尺寸（120 / 64 / 32）× 浅 / 深两套色板。纯矢量、无外部依赖，文字仅作标注。它是**规格示意**而非运行时资源——运行时按 §6.3 规则用原生矢量绘制，或以此为底改写。
