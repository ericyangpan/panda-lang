<h1>
  <a href="https://dotpanda.dev/zh-Hans/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="brand/panda-dark.svg">
      <img src="brand/panda.svg" width="244" alt="Panda">
    </picture>
  </a>
</h1>

[English](../README.md) · **简体中文**

Panda 是一门静态类型编程语言。其设计使代码便于人类阅读，利于智能体编写，并由编译器验证。

函数声明会写明返回值、可能发生的错误和所需的外部能力。编译器根据这份契约检查每一次调用。

**Panda 0.26.0** 是开发版。它能把单个源文件或包含多个包的项目编译为 WebAssembly 或原生可执行文件，支持显式入口、UTF-8 字符串、标准输入、值类型、受检查的修改操作、效应别名、可恢复错误、借用视图和独占缓冲区。Panda 源文件使用 `.panda` 扩展名，例如 [`square.panda`](../examples/0.1/square.panda)。

```panda
fn square(x: Int) -> Int
  fails Overflow

  try (x * x)

fn main()
  uses Console

  match square(12)
    Ok(value) -> do print(value)
    Err(_) -> do print(-1)
```

这个程序输出 `144`。乘法本身没有副作用，但 64 位有符号整数的平方可能溢出。`try` 将溢出错误传给调用方，由调用方决定如何处理。`do` 标明这里会与控制台交互。

`square(12)` 和 `square(x: 12)` 都合法。[参数声明](language/core.md#signatures-and-calls)中的 `*` 表示其后传入的实参必须带标签。例如，声明为 `fn connect(host: String, *, port: Int = 443, timeout: Int = 30)` 时，调用 `connect(host, timeout: 60)` 会沿用默认端口 443。

**[Panda 1.0 目标规范](release-1.0.md)** · [一致性测试](release-1.0.md#conformance-index) · [兼容性](release-1.0.md#compatibility) · [0.26 升级说明](release-1.0.md#upgrading-to-026) · [从 0.x 升级](language/core-scope.md#migration-from-04) · [重建引导种子](release-1.0.md#rebuild-the-seed)

根据 `panda --version` 输出的版本号，在[文档索引](https://dotpanda.dev/versions.json)中查找对应的[英文参考文档](https://dotpanda.dev/docs/)或[中文文档](https://dotpanda.dev/zh-Hans/docs/)。[本地指南](language/core-scope.md)对应当前工作副本。各组件的源码提交、安装检查和配套编辑器版本见[生态系统验证指南](tooling/ecosystem.md)。

## 快速开始

如果你使用预编译开发包，请参阅[离线安装、升级与回滚](tooling/installation.md)。从源码[构建 Panda 发布版](tooling/installation.md#build-paths)需要稳定版 Rust 1.88 或更高版本、Cargo、Clang、宿主平台的 SDK 和链接器，以及 Python 3.9 或更高版本。构建 macOS 开发包还需安装 CMake，并在 Ninja 和 Make 中任选其一。在仓库根目录运行以下命令。

```sh
if [ "$(uname -s)" = Darwin ]; then python3 tools/build-llvm.py; fi
python3 tools/distribute.py build
export PATH="$PWD/target/release:$PATH"
panda capabilities --find join
panda capabilities std.text.split --json
panda capabilities Array.get --json
panda check examples/0.1/square.panda
panda lint examples/0.1/square.panda
panda check --json examples/design/transfer.panda
panda run examples/0.1/square.panda
panda run examples/0.2/readings.panda
printf '熊猫 ERROR\n' | panda run --locked examples/0.5/log_check
panda build examples/0.1/square.panda -o target/square.wasm
panda run --profile memory examples/0.3/exclusive.panda
```

`check` 和 `build` 默认在成功时不输出任何内容。`check --json` 输出[结构化报告](tooling/agent-interface.md)，格式由[带版本号的 JSON Schema](tooling/agent-interface.md#json-schemas) 定义。

默认情况下，`build` 将包的构建产物放在 `target/wasm/` 或 `target/native/` 中。编译单个文件时，产物位于源文件所在目录下的 `target/standalone/wasm/` 或 `target/standalone/native/` 中。

`run` 使用内嵌的 Wasm 宿主。请只运行可信程序。[控制台宿主](compiler/first-programs.md)可以打印 `Int`、`Float`、`Decimal`、`Bool` 和 `String` 类型的值，每次最多读取 16 MiB 的 UTF-8 数据。宿主不限制执行时间。

## 编辑器支持

配置[LSP 客户端](tooling/editor.md)，让它为 `.panda` 文件启动 `panda lsp`。它可以检查尚未保存的文档，分别报告互不依赖的错误，显示解析后的签名和 API 注释，定位声明和引用，提供名称补全，并按需格式化文档。

## 过滤日志

[行过滤器](../examples/README.md#017-line-filter)每次读取[一行 UTF-8 文本](language/standard-library.md#line-input)，支持超过 16 MiB 的输入流，读到匹配的行就立即输出。

```sh
printf 'info ready\nERROR 熊猫\n' | panda run examples/0.17/find_lines --locked -- error --ignore-case --line-number
```

## 用 Panda 编写编译器前端

这个[编译器前端](../examples/README.md#018-panda-front-end)能对自己的源码做词法分析，也能跨多个已明确授权访问的文件解析整数常量。它生成的 Wasm 模块将这些常量导出为不可变全局变量。[引导指南](compiler/bootstrap.md#panda-front-end)介绍了当前支持的语言子集，以及实现自举还需完成的工作。

```sh
printf 'const answer = base * 2\nconst base = 21\n' | panda run examples/0.18/frontend --locked -- constants
```

## 将 CSV 转换为 JSON

[CSV 转换器](../examples/csv_to_json/README.md)将所有字段都视为文本。加上 `--header` 后，程序将首行作为字段名，把每行数据转换为一个 JSON 对象，保留字段开头的零和引号内的换行符。

```sh
panda run examples/csv_to_json --locked -- --header < examples/csv_to_json/orders.csv
```

在自己的项目中，运行 `panda pkg add csv --sdk`，然后在源码中写入 `use csv`。运行 `panda doc vendor/csv --locked` 可查看已安装的 `csv` 包的公开 API。[SDK 随附的包](compiler/projects.md#bundled-sdk-packages)还支持 Base64、字节的十六进制表示和 URL 组成部分的编解码。这四个包都可以离线安装。

## 处理 JSON

可以用 [JSON 字面量](language/json-literals.zh-Hans.md)写固定的请求体或事件。编译器检查 JSON 语法，生成紧凑的 `String`。用 `json.decode[T]` 可以读取有类型的值。

[延迟报告](../examples/README.md#023-latency-report)计算中位数，并统计耗时低于、等于和高于各个时限的请求数。程序只对样本排序一次，然后针对每个时限做两次二分查找。

```sh
panda verify examples/0.23/latency
panda run examples/0.23/latency --locked < examples/0.23/latency/samples.json
```

[相册对比](../examples/README.md#022-photo-album-changes)读取两份以 JSON 表示的照片路径列表，按路径首次出现的顺序报告新增和移除的照片，每条路径只报告一次。新增照片的标题取自去掉扩展名的文件名。

[库存报告](../examples/README.md#019-stock-report)统计 JSON 数组中各个商品代码出现的次数。单元测试和属性测试覆盖空输入、扫描顺序和商品总数。

```sh
panda verify examples/0.19/stock_report
panda run examples/0.19/stock_report --locked < examples/0.19/stock_report/scans.json
```

[配送调度程序](../examples/README.md#020-dispatch)将配送任务插入路线。如果插入位置无效，程序会恢复等候队列。已成功的预订可以按相反顺序撤销。

[订单应用](../examples/0.12/orders/src/main.panda)按客户分组，用十进制数汇总订单金额。它可以从文件或标准输入读取数据，也可以按状态筛选。关于类型化数组、字符串键映射和各项编解码操作，请参阅[标准库参考](language/standard-library.md)和[跨语言性能测量](compiler/performance.md#cross-language-measurements)。

```sh
panda run examples/0.12/orders -- - paid < examples/0.12/orders/orders.json
```

## 并发程序

`panda batch` 并发处理彼此独立的输入行，按输入顺序输出结果。`panda serve` 在本机回环地址启动 HTTP 服务，为每个请求创建独立的 Wasm 实例。两者都[限制并发工作线程的数量](language/concurrency.md)。

```sh
printf '10\n-23\n' | panda batch benchmarks/agent/reference/square.panda --workers 2
panda verify examples/0.15/word_service --host serve
panda serve examples/0.15/word_service --locked --listen 127.0.0.1:8080
```

## 网络与原生适配器

[状态查询客户端](../examples/0.14/fetch/src/main.panda)从[已获授权的 HTTP(S) 端点](language/programs.md#host-backed-standard-modules)读取 JSON。[SQLite 应用](compiler/foreign-bindings.md#sqlite-example)通过经过检查的 C 适配器统计标签。两个程序都可以在 WebAssembly 和原生目标上运行。运行时要求逐项明确授权访问外部资源。

## 集合与数值

[订单索引](../examples/0.11/order_index.panda)使用 `Map[String, Array[Order]]` 按客户归集记录。标准库用 Panda 实现了[数组扩容](../sdk/std/array.panda)和[有序映射](../sdk/std/map.panda)。编译器和运行时负责检查底层存储操作。另见[集合语义](language/types.md#collections-and-text)和[存储开销测量](compiler/memory-report.md)。

[集合运算](language/standard-library.md#set-operations)保留元素首次出现的顺序。可以使用[`swap!` 和 `reverse!`](language/standard-library.md#reordering-arrays) 按索引修改数组，使用[`get_or_insert!` 和 `merge!`](language/standard-library.md#updating-maps) 按键更新记录。[整数辅助函数](language/standard-library.md#integer-signs-parity-and-common-factors)覆盖 64 位有符号整数的全部取值，结果无法表示时会报告溢出。

[词频统计程序](../examples/0.7/word_count/src/main.panda)使用映射，并在查找时匹配 `Some` 和 `None`。[计算器](../examples/0.7/calculator/src/main.panda)演示了带检查的算术运算、精确的十进制除法和显式舍入。[属性测试和文档示例](tooling/testing.md)与固定测试用例共用同一个测试运行器。

```sh
printf '熊猫 panda 熊猫\n' | panda run examples/0.7/word_count --locked
printf '5 decimal 2\n' | panda run examples/0.7/calculator --locked
panda test examples/0.7/calculator --seed 42 --json
panda verify examples/0.7/word_count
```

[集合视图](language/types.md#collections-and-text)决定迭代时以什么为单位。`get` 在找不到元素时返回空值。可以用[`value_or`](language/standard-library.md#optional-values) 提供默认值，也可以用 `require` 返回指定的错误。[资源契约](language/memory.md#storage-cost-contracts)可以在编译期禁止堆分配。运行 `python3 tools/check-numbers.py --panda target/release/panda`，可对照独立的参考实现，比较三个宿主上的数值行为。

## 接口、能力和 JSON

[配置读取程序](../examples/0.8/config/src/main.panda)校验端口号，为缺失的字段填入默认值，并输出紧凑格式的 JSON 对象。测试时从内存读取，应用运行时从文件读取。宿主只允许程序访问当前目录下获准读取的指定相对路径。[支付示例](../examples/0.8/mock_payment/src/main.panda)使用离线响应。

```sh
panda verify examples/0.8/config
(cd examples/0.8/config && panda run --locked --allow-read config.json)
panda inspect main --project examples/0.8/mock_payment --json
panda run examples/0.8/mock_payment --locked --mock-network receipt
```

通过[接口值与泛型约束](language/interfaces.md)选择行为，通过[能力契约](language/effects.md)限定实现能使用的能力。使用[JSON 派生](language/derivation.md)可以分别生成编码和解码实现。

## 库与代码生成

[Git 依赖](compiler/projects.md#pinned-git-dependencies)固定到明确的提交。运行 `panda pkg fetch --locked` 恢复对应的工作副本。`panda pkg pack --source demo -o demo-source` 会导出一个[可迁移的源码项目](compiler/projects.md#source-packages)，其中包含所有已解析的依赖，可供离线构建。

对于已锁定依赖的库，`panda pkg pack` 会生成 [`Panda.pandai` 和 `Panda.pandao`](compiler/module-interfaces.md#portable-libraries)。接口文件描述公开 API，目标文件包含可移植的实现。即使拿不到库的源码，使用者也可以通过 `panda pkg add` 和常规导入使用它。编译器会验证这两个文件。

[原生 SDK 包](compiler/module-interfaces.md#native-zlib)提供对 macOS 和 Linux 系统自带 zlib 的访问。[代码生成器](compiler/module-interfaces.md#bounded-source-generation)只在收到明确请求时运行，并在写入生成结果前检查整个项目。

```sh
panda pkg generate examples/0.9/features --input options.json --json
panda verify examples/0.9/features
panda run examples/0.9/features --locked
panda inspect main --project examples/0.9/compression --locked --json
```

## 项目与智能体工具

[账户库](../examples/0.6/bank/src/accounts/account.panda)使用目录模块和类型级工厂方法。[对账单应用](../examples/0.6/statement/src/application.panda)从另一个包中验证该库的公开 API。关于绑定、参数标签、模块标识、对象构造和测试的变化，请参阅[迁移对照表](language/core-scope.md#migration-from-04)。

```sh
panda verify examples/0.6/bank
panda verify examples/0.6/statement
panda doc examples/0.6/bank
panda run examples/0.6/statement --locked
```

也可以试试本仓库中的[报告项目](../examples/0.4/report/src/main.panda)。它会检查本地依赖，只要有一条读数处理失败，就会回滚整个批次。

```sh
panda build examples/0.4/report --locked
panda verify examples/0.4/report
panda run examples/0.4/report --locked
panda inspect Output --impact --project examples/0.4/report
panda inspect normalize --memory --project examples/0.4/report
```

运行 `panda init demo` 创建或初始化目录，省略路径则初始化当前目录。加上 `--lib` 可创建库项目。用 `panda init 气象站 --name weather_station` 可以为使用 Unicode 目录名的应用指定 ASCII 包名。

应用模板和库模板都把测试放在 `src/math/square_test.panda` 中，与 `square.panda` 位于同一目录。在项目目录中运行 `panda test --locked` 执行测试。在新建的应用中，`panda run --locked` 会输出 `144`。运行 `panda doc` 查看公开 API。[项目指南](compiler/projects.md)介绍了模块、依赖和可复现构建。

运行 [`panda verify`](tooling/verification.md) 可对锁定依赖的项目执行编译检查、静态分析和测试。单独运行 `panda check` 可以检查语言错误。`panda lint` 检查排版、命名、未使用的导入以及多余的权限声明。

如果 `../approved` 中保存了可信的项目基线，且两个项目都已锁定依赖，可以运行 [`panda review ../approved --project .`](tooling/agent-interface.md#baseline-review) 检查本次改动。命令会分别验证两个项目，再用基线中的测试检查当前实现。加上 `--protect 'eligible?'` 后，只要 `eligible?` 规则或其依赖的定义发生变化，命令就会提示需要审查，即使所有测试都通过。

只需调整排版时运行 `panda fmt`。要应用所有已验证的修复，运行 `panda fix`。这两个命令都可以加上 `--dry-run` 预览改动。

## 原生构建与验证

`panda build` 默认生成 WebAssembly。加上 `--target native` 可构建在本机运行的可执行文件。Panda [直接生成 LLVM IR](compiler/llvm.md)，并链接为[当前宿主平台](tooling/installation.md#native-build-requirements)预编译的 SDK 组件。macOS 开发包中的编译器内置 LLVM 和 LLD，无需安装 Xcode 或 Command Line Tools 即可编译原生应用。使用已安装的 Panda 编译器构建应用无需 Rust 工具链、Cargo 或 C 编译器。

原生构建默认采用[均衡优化](tooling/cli.md#native-optimization)。使用 `--optimize size` 可优先缩减代码体积，使用 `--optimize speed` 可优先提高吞吐量。

```sh
mkdir -p target
panda build examples/0.3/views.panda --target native -o target/views
./target/views
```

[SDK](../sdk/README.md) 随附实验性的 [GUI 包](../sdk/gui/README.md)，提供窗口和 WebView。在 macOS 上，可以用 `--target native --host gui` 构建 [DeepSeek Chat 示例](../examples/desktop/deepseek/README.md)。示例的事件循环由 Panda 代码驱动。

独立宿主和完整测试套件需要 Node.js。在 macOS 和 Linux 上单独运行 zlib 桥接测试，需要 `rustc`、名为 `cc` 的 C11 编译器、开发头文件和系统 zlib（1.2.9 至 1.x）。在这些系统上运行 `python3 tools/check-zlib.py --panda target/release/panda` 可验证互操作性。加上 `--bridge` 可一并运行参考桥接实现的测试。独立宿主直接读取 Wasm 二进制文件，保留整数的全部 64 位。

将 `panda` 加入 `PATH`，或把 `PANDA` 指向可执行文件。运行 `python3 tools/change_impact.py` 查看工作区改动范围，或用 `python3 tools/change_impact.py --base origin/main --head HEAD` 比较两次提交。[变更影响表](tooling/ecosystem.md#change-impact)列出每类功能需要复核的编译器、官网和编辑器接口。

[持续集成](../.github/workflows/ci.yml)先检查打包资源和文档链接。只修改根目录 README 或普通指南的拉取请求可跳过编译。其他拉取请求在 macOS 上检查格式、Clippy、调试版测试和配套接口。推送到 `main` 后，[开发进展检查](../.github/workflows/progress.yml)按最近通过的提交判断是否需要运行 Linux 测试和覆盖率。仅修改普通指南时保留原来的实测提交。验收索引和两份路线图是进展页的数据来源，仍需运行检查。

在 **Actions → CI → Run workflow** 中，默认的 `macos` 会重跑开发检查。`macos-kit` 验证完整的 Mac 安装包，`windows-linux` 同时验证另外两个平台，也可用 `windows` 或 `linux` 单独复验一个平台。只有 `all` 会把三个平台的安装包与指定版本的官网和编辑器一起验收。

[性能与可靠性指南](compiler/performance.md)涵盖与 Rust、Go 和 TypeScript 的比较、可重复的编译器变异测试、随机生成的 JSON 和回滚用例，以及大规模依赖图。

完成发布构建后，运行 `python3 tools/check-release.py`。脚本会在构建应用时从 `PATH` 中排除 Rust 编译器、Cargo 和 C 编译器。它还会对照两份示例，检查[从 0.4 升级](language/core-scope.md#upgrade-fixture)的过程，在链接使用方之前移除库源码，并核对三个宿主的输出和错误。传入 `--reference /path/to/another/panda --json` 可与独立构建的编译器对比，并生成摘要报告。脚本需要 Python 3.9 或更高版本，只修改临时副本。

完成发布构建后，在 macOS 或 Linux 上运行 `python3 tools/test-filesystems.py target/release/panda`，在 Windows 上运行 `python tools/test-filesystems.py target/release/panda.exe`。脚本会测试宿主文件系统。在 macOS 上，它还会临时创建区分大小写的 APFS 卷，以及 HFS+、exFAT 和 FAT32 卷。在 Linux 上，如果 `/dev/shm` 已挂载且可写，脚本也会利用这个挂载点。

在每种文件系统上，多个独立的 CLI 进程并发构建三份产物并运行 `pkg lock`，分别覆盖锁文件缺失、过期和最新三种状态。[并发测试](../src/project/install/timing.rs)在验证过程中的指定时刻切换目录链接、替换文件。附加卷还会运行一组共用的 Rust 测试，覆盖名称、路径、代码生成、复制中断和回滚。

跨卷测试把项目与锁文件放在一个文件系统上，把依赖和输出放在另一个文件系统上，随后交换两者。脚本另行测试硬链接、Unix 套接字和允许执行程序的挂载点。在 macOS 的 exFAT 和 FAT32 卷上，目录链接测试不依赖硬链接。

在本地快速验证时，按改动范围选择对应的命令。控制台测试分别在本机原生目标、内嵌 Wasm 引擎和 Node.js 上运行 Panda 程序。Cargo 的静默模式仍会显示失败详情。

| 改动范围 | 针对性检查 |
| --- | --- |
| 数组和映射操作 | `cargo test --locked -q --test console -- array_sdk:: map_sdk:: collections_sdk::` |
| 写时复制与存储 | `cargo test --locked -q --test storage` |
| JSON 编解码 | `cargo test --locked -q --test console --test text --test check -- json` |
| 编辑器与智能体查询 | `cargo test --locked -q --test projects -- editor:: queries:: schemas::` |

如果一批改动涉及多个部分，可以在本地运行以下完整测试套件。各平台的完整检查还覆盖发布版、原生文件系统、安装、升级和回滚。

```sh
node tools/run-wasm.mjs target/square.wasm
cargo test --locked
cargo test --locked --release
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
node tools/memory-workloads.mjs
```

[示例程序](../examples/README.md)覆盖递归、循环、本地账户间的转账，以及发生溢出后继续处理的情况。各版本支持的语言子集和验收用例见 [0.1 核心语言](compiler/wasm-mvp.md)、[0.2 函数契约](compiler/contracts.md)、[0.3 所有权与原生目标](compiler/ownership.md)和[项目支持](compiler/projects.md)。

[用 Panda 编写的排版扫描器](../examples/README.md#10-layout-scanner)读取源文件，再把词法单元的位置以二进制形式写入文件。读取和创建文件需要分别授权。[一致性测试](../src/lexer/layout_tests.rs)会将这些记录与 Rust 编译器的结果对照。

## 设计原则

**最大化端到端开发效率。** 在保证正确性、安全性并履行公开契约的前提下，Panda 力求降低从明确意图到实现、验证、审查、部署和长期维护的总成本。

1. **精简语言，强化组合。**
2. **让代码更容易推理，哪怕多写几个字。**
3. **显式声明契约，局部推断类型。**
4. **默认采用值语义。**
5. **让计算过程清晰可见，显式标明副作用。**
6. **每一次变换都必须保持语义不变。**

[语言设计](language/core-scope.md#design-principles)介绍了这六项原则如何指导语言规则、编译器检查和标准库的设计。

## 语言与编译器指南

[语言设计](language/core-scope.md)记录已采纳的设计决策，[当前编译器规范](release-1.0.md)说明已实现的范围。另见[设计冻结范围](freeze-1.0.md)、[路线图](roadmap.md)、[实现纲要](implementation-1.0.md)和[自举计划](compiler/bootstrap.md)。文档中的 **Accepted** 表示已采纳的语言决策，**Draft** 表示候选设计，**Open** 表示仍待讨论的问题。参考片段可能省略上下文，或使用未来版本的特性。

- [程序与标准库](language/programs.md) · [派生实现](language/derivation.md) · [Panda 中间表示](compiler/pil.md)
- [Panda 风格指南](language/style.md) · [语言决策与迁移](language/core-scope.md) · [值、绑定与调用](language/core.md) · [控制流](language/control-flow.md)
- [基本类型](language/types.md) · [数值转换](language/numeric-conversions.md) · [算术](language/arithmetic.md)
- [类型标识](language/type-identity.md) · [模块、名称与可见性](language/namespaces.md) · [整数细化类型](language/refinements.md) · [验证错误](language/validation-errors.md)
- [函数契约](language/contracts.md) · [效应](language/effects.md) · [可恢复错误](language/errors.md) · [内存与失败原子性](language/memory.md)
- [接口与关联声明](language/interfaces.md) · [模块接口、外部函数接口与执行上下文](compiler/module-interfaces.md)
- [Wasm 目标](compiler/wasm-mvp.md) · [已实现的契约检查](compiler/contracts.md) · [所有权与原生构建](compiler/ownership.md) · [内存测量](compiler/memory-report.md)
- [命令行参考](tooling/cli.md) · [项目、导入与构建](compiler/projects.md) · [工具与智能体接口](tooling/agent-interface.md) · [测试契约、性质与文档示例](tooling/testing.md)
