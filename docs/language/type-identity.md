# 类型身份、别名与取值约束

**已确认**使用 `alias` 为已有类型定义透明别名，使用 `type` 声明独立身份。别名不会改变原有身份、约束或构造失败类型。下文的单值构造、权限与谓词语法为草案。区间推导见[整数精化](refinements.md)。

## 三个独立问题

| 问题 | 语法 | 约束 |
| --- | --- | --- |
| 能否给现有类型取一个短名字？ | `alias Users = Array[User]` | 两个名字表示同一类型 |
| 能否阻止值域相同的业务值混用？ | `type UserId = Int` | 新声明有独立身份 |
| 哪些值满足要求？ | `Int[0..=255]`、`String where valid_email?(@)` | 限制允许的值 |

声明左侧决定是否引入新身份，右侧描述表示和约束。允许无损数值转换只是数值兼容条件，不能绕过领域类型的身份检查。

```panda
alias IdNumber = Int[1..=1000000]
type UserId = IdNumber
type OrderId = IdNumber
alias CustomerId = UserId
```

这里的上界仅为示例。展开 `CustomerId` 得到 `UserId`，到此停止。编译器可以知道底层表示和范围，但在判断实参是否匹配时不能继续抹去名义身份。身份取决于声明，两个模块各自声明的同名类型也不同。

## 构造和使用

```panda
fn same_user(a: UserId, b: UserId) -> Bool
  a == b
```

下表假定 `u: UserId`、`c: CustomerId`、`o: OrderId`、`n: IdNumber`、`raw: Int`，并假定类型允许同型相等比较。

| 表达式 | 候选结果 |
| --- | --- |
| `same_user(u, c)` | 合法，别名保留原身份 |
| `same_user(u, o)` | 身份不同，拒绝。诊断指向两处类型声明 |
| `same_user(u, n)`、`same_user(u, 42)` | 缺少显式构造。数字字面量可直接定型为基础数值，不能凭空取得业务身份 |
| `same_user(u, UserId(n))` | 合法，输入已满足完整范围 |
| `id = try UserId(raw)` | 检查范围，成功后建立身份，越界按[验证错误草案](validation-errors.md)传播 `Invalid[UserId]` |
| `UserId(o)` | 不自动拆开另一名义类型。业务映射需有明确的实现 |
| `u + 1` | 默认不继承底层整数的算术运算 |

名义类型可以拥有自己的 `extend`。透明别名不能成为新的方法归属或独立的重载候选。可变参数要求同一类型，不能以共享表示为由把 `mut UserId` 当作 `mut Int` 使用。构造权限和显式读取底层值的接口待模块系统确定。

## 声明式验证

```panda
type Email = String where valid_email?(@)
alias ContactEmail = Email

fn parse_contact(raw: String) -> Email
  fails Invalid[Email]

  try Email(raw)
```

这里的 `Invalid[Email]` 是[验证错误草案](validation-errors.md)中的构造失败类型。`@` 在约束内代表本次待验证的底层值，例中为 `String`，不指向尚未构造完成的 `Email`。

- 区间由语言内置规则证明。一般谓词只要求接收候选值并产生 `Bool`，不得声明外部效果、修改输入或传播可恢复失败。编译器无需证明任意谓词等价或终止。
- 从原始字符串构造时显式验证。已有合法的 `Email` 在复制、传参或使用别名时不重复验证。别名不增加验证，也不取消原类型的约束。
- 构造时的检查只证明该值满足指定谓词。邮箱所有权、投递能力和数据库唯一性依赖外部状态，须用带 `uses` 的独立操作表达。
- 首版仅让谓词约束具有稳定值语义的输入。禁止直接借出可修改底层表示的引用。更新先构造新值，成功后再替换。反序列化等入口同样必须维护约束。

## 与错误集合的关系

`alias ConfigError = FileError | ParseError` 只命名已有联合，允许按集合包含规则直接传播。独立声明的错误枚举有自己的身份，底层错误进入该枚举前需显式映射。将公共别名改为名义类型会改变调用契约，应出现在语义差异报告里。
