# 可恢复错误

## 声明与传播 · 已确认

可恢复失败通过类型系统表达。函数签名中的 `-> T` 描述成功结果，`fails` 描述可能交给调用者的错误，`uses` 描述执行中需要的外部效果。需要两种契约时按此顺序书写。

```panda
fn parse_age(text: String) -> Int
  fails ParseError, InvalidAge

  age = try parse_int(text)

  if age < 0 or age > 150
    fail InvalidAge(age)

  age
```

这里的 `InvalidAge(age)` 是示例中显式定义的业务错误。精化类型构造失败的标准库表示 `Invalid[T]` 见[验证错误草案](validation-errors.md)。

- 正常完成时返回成功值，不需要在函数体内手写 `Ok`。
- `fail error` 退出当前函数。错误类型必须由当前函数的 `fails` 覆盖。
- `try` 取得成功值，失败时把错误传播给当前函数的调用者。只允许传播签名覆盖的错误。
- `?` 保留给谓词命名。错误传播不用后缀问号。
- `fail` 和 `try` 不跨越未处理或未声明的函数边界，不依赖传统的异常栈展开。

| 操作 | 正常取值的例子 |
| --- | --- |
| 纯计算 | `amount = total(items)` |
| 可失败的纯计算 | `age = try parse_age(text)` |
| 外部读取 | `now = do clock.now()` |
| 可失败的外部读取 | `text = try do file.read_text(path)` |

## 错误作为值 · 草案

`Option[T]` 表达值可能不存在。`Result[T, E]` 保存已经完成的成功或失败结果。一次声明 `fails E` 的调用可以保留为结果值，交给另一个函数或稍后匹配。

```panda
type Option[T]
  Some(value: T)
  None

type Result[T, E]
  Ok(value: T)
  Err(error: E)
```

假设 `parse_int` 声明 `-> Int` 和 `fails ParseError`，则 `r = parse_int(text)` 保存 `Result[Int, ParseError]`，而 `n = try parse_int(text)` 取得 `Int` 或提前退出。

```panda
fn load_previous_result(id: JobId) -> Result[Report, JobError]
  fails DatabaseError
  uses Database.Read

  try do database.read_result(id)
```

这里假设数据库接口本身返回一份已保存的任务结果，并可能因查询失败产生 `DatabaseError`。`try do load_previous_result(id)` 只传播本次读取的失败，读取成功后仍有一份 `Result[Report, JobError]`。不能自动合并两层结果。

## 本地处理 · 草案

原样传播使用 `try`。需要默认值、记录错误或改变错误含义时，使用穷尽的 `match`。

```panda
port = match parse_int(text)
  Ok(n)  -> n
  Err(_) -> 8080
```

```panda
config = match do load_config(path)
  Ok(value)  -> value
  Err(error) ->
    do log.warn(error)
    Config.default()
```

这里假设记录日志本身不会失败。局部处理后无需向外声明已经处理的错误。调用与记录日志所需的效果仍受 `uses` 检查。

## 错误组合与检查 · 草案

按[透明别名规则](type-identity.md)，错误联合的候选表示为 `alias ConfigError = FileError | ParseError`。如果被传播错误是当前函数失败集合的子集，允许直接传播。不同抽象层之间改变错误含义时需要显式映射。公共接口新增错误时，应列出受影响的调用者和未穷尽的匹配位置。

编译器应检查未处理的结果，包括立即丢弃和仅绑定后未使用。明确忽略错误的语法、`Option` 的解包规则、错误联合的类型身份、失败时的资源清理、`panic` 和越界处理均待定。失败对传入值的影响见[失败原子性](memory.md)。
