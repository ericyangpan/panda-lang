# Panda

Panda 是一门为人类阅读、Agent 编写和编译器验证而设计的通用编程语言。目标是让日常应用代码保持简洁，让需要精确控制内存的程序也能使用同一套语言和工具。

**当前处于语言设计阶段。** 仓库包含设计规范、示例和验收标准，尚无可运行的编译器或 CLI。

```panda
fn square(x: Int) -> Int
  x * x

do print(square(12))
```

[Panda 0.1](docs/compiler/wasm-mvp.md) 的第一个验收目标是把[这段程序](examples/0.1/square.panda)编译成 WebAssembly，由宿主执行并输出 `144`。乘法留在纯函数里，`do` 标出与终端的交互。

## 从一行调用读懂函数契约

```panda
fn read_count(path: Path) -> Int
  fails ReadError, ParseError
  uses FileSystem.Read

  text = try do file.read_text(path)
  try parse_int(text)
```

`read_count` 成功时给出整数。读取文件需要外部能力，也可能失败，所以第一行调用同时出现 `do` 和 `try`。解析文本也可能失败，但不依赖外部环境，所以第二行只有 `try`。这里的库名和类型名仅用于说明后续语言设计。

## 设计原则

**A small language with powerful composition.** 保持语言核心小而严谨，让已有机制能够相互组合。新增能力优先用普通类型、函数和标准库表达。引入新的语言规则时，应能说明它提供了哪些现有机制无法可靠保证的性质，或消除了哪些可测量的成本。

**Optimize for reasoning, not typing.** 优先降低人类和 Agent 的推理成本。允许多写几行，让读者从声明和调用处就能判断类型身份、修改权限、外部交互和失败路径。省下的字符数无法单独证明一条新规则值得引入。

| 原则 | 在代码中的体现 |
| --- | --- |
| One concept, one idiom | 一个接口只有一种调用形式，函数和方法都带括号。 |
| Make computation visible | 字段访问不调用用户定义的 getter。运算符只能表达受限的纯计算。 |
| Make side effects explicit | `mut` 和 `!` 标记修改权限，`uses` 和 `do` 标记外部交互。 |
| Expressions by default | 分支和循环可以产生值，所有正常完成路径都要有类型兼容的结果。 |
| Value semantics by default | 修改一个普通值不会改变另一个值。实现可以共享和复用存储。 |
| Progressive complexity | 普通代码依赖自动管理，需要时才引入独占访问、借用和内存成本约束。 |
| Agent-friendly by design | 编译器能定位契约变化，区分机械修复与需要作者判断的修改。 |

## 阅读指南

| 想了解什么 | 文档 |
| --- | --- |
| 哪些规则值得保留，哪些可以简化 | [语言核心与简化建议（草案）](docs/language/core-scope.md) |
| 如何定义类型、方法和可变参数 | [值、绑定与调用](docs/language/core.md) |
| 业务类型何时可以互换，输入在哪里验证 | [类型身份与别名](docs/language/type-identity.md) · [整数精化](docs/language/refinements.md) · [验证错误](docs/language/validation-errors.md) |
| 分支和循环在什么情况下产生值 | [表达式与控制流](docs/language/control-flow.md) |
| 如何区分纯计算、外部交互和失败传播 | [外部效果](docs/language/effects.md) · [可恢复错误](docs/language/errors.md) |
| 哪些修改需要保留原值，如何避免复制 | [内存与失败原子性](docs/language/memory.md) |
| 设计在完整程序里如何组合 | [Panda by Example](examples/README.md) |
| 编译器、CLI 和 Agent 接口如何验收 | [首个 Wasm 目标](docs/compiler/wasm-mvp.md) · [工具链](docs/tooling/agent-interface.md) |
| 各版本范围和待决问题 | [路线图](docs/roadmap.md) · [基础类型议题](docs/language/types.md) |

## 文档状态

- **已确认（Accepted）** 表示语言设计共识。实现进度由各版本验收结果决定。
- **草案（Draft）** 表示具体候选方案，示例可用来检验它的表达力和成本。
- **待定（Open）** 表示尚未选择的语义或语法。示例中的拼写不构成承诺。

各节按标题标注状态。代码片段采用两空格缩进。语言参考中的例子可以省略上下文，独立程序和预期结果见示例目录。
