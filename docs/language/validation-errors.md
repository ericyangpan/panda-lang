# 精化类型的构造失败

**首选草案。** 标准库提供一个泛型错误类型 `Invalid[T]`，表示候选值未通过目标类型 `T` 的约束。编译器检查构造与失败传播，沿用普通泛型的类型身份规则，无需为每条精化声明生成新的错误类型或关联名称。

## 构造契约

```panda
type Email = String where valid_email?(@)
alias ContactEmail = Email

fn parse_contact(raw: String) -> Email
  fails Invalid[Email]

  try Email(raw)
```

`where` 接受一个纯的、不修改输入且不会传播失败的布尔谓词。多个条件可以在谓词函数内组合。谓词返回假时，构造失败。标准错误不保存原始输入、谓词源码或用户提示语。

下表假定输入已具有正确的底层类型，但尚未证明满足约束。

| 声明 | 构造失败类型 | 身份 |
| --- | --- | --- |
| `type Email = String where valid_email?(@)` | `Invalid[Email]` | 由目标类型确定 |
| `alias ContactEmail = Email` | `Invalid[ContactEmail]` | 与 `Invalid[Email]` 相同 |
| `type LoginName = String where valid_email?(@)` | `Invalid[LoginName]` | 与 `Invalid[Email]` 不同，即使共用谓词 |
| `alias Pixel = Int[0..=255]` | `Invalid[Pixel]` | 与 `Invalid[Int[0..=255]]` 相同 |
| `type Channel = Pixel` | `Invalid[Channel]` | 与 `Invalid[Pixel]` 不同 |

已验证的值经复制、传参或透明别名使用时无需重新验证。反序列化必须维护同一约束，不能通过借出可变的底层值绕过检查。区间证明能保证构造成功时，适用[整数精化规则](refinements.md)。

## 业务错误

`Invalid[Email]` 只说明目标约束未满足。若调用者要区分空输入和格式错误，可以在普通函数中声明业务契约。

```panda
type ContactError
  Empty
  InvalidFormat

fn parse_email(raw: String) -> Email
  fails ContactError

  if raw.empty?()
    fail Empty

  match Email(raw)
    Ok(email) -> email
    Err(_)    -> fail InvalidFormat
```

这里假设邮箱谓词拒绝空字符串，非空输入的所有验证失败都归入格式错误。空输入直接返回 `Empty`，其他输入只执行一次邮箱构造。若同一表单有两个邮箱字段，字段归属也由各自的调用位置显式标明。布尔谓词本身无法提供更细的失败原因。

## 边界用例

| 场景 | 预期 |
| --- | --- |
| `fails Invalid[Email]` 的函数传播 `try ContactEmail(raw)` | 通过 |
| 同一函数传播 `try LoginName(raw)` | 拒绝，指出缺少 `Invalid[LoginName]` |
| `p: Pixel = 256` | 字面量定型失败，编译期诊断 |
| `raw: Int` 的运行时值为 256，执行 `Pixel(raw)` | 产生可匹配的 `Invalid[Pixel]` 失败 |
| 先计算 `a + b` 再构造 `Pixel`，加法溢出 | 按[算术草案](arithmetic.md)产生 `Overflow`，尚未进入区间验证 |

相关设计见[类型身份与别名](type-identity.md)和[错误传播](errors.md)。
