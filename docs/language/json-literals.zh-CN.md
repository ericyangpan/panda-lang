# JSON 字面量

[English](json-literals.md) · **简体中文**

Panda 0.25.3 允许在源文件中直接写一份固定的 JSON 对象或数组。编译器检查语法，删去字符串外的空白，得到一个普通的 `String`。定义字面量无需导入模块，也不需要在运行时构造一棵 JSON 对象树。

## 一份请求体，三种用法

下面的程序先输出一份固定报文，再把另一份报文作为字符串编码，最后尝试把一个合法的 JSON 数组读成 Panda 整数数组。

```panda
use std.json

const body = json {"amount": 1.2300E+02, "note": "A  B"}

fn main()
  fails json.EncodeError
  uses Console

  do print(body)
  do print(try json.encode(json {"x": 1}))
  match json.decode[Array[Int]](json [1, 1e400])
    Ok(values) -> do print(values.length())
    Err(problem) -> do print(problem.path())
```

```text
{"amount":1.2300E+02,"note":"A  B"}
"{\"x\":1}"
$[1]
```

第一行保留了数字的写法和两个空格。第二行的外层引号来自 `json.encode`，它把整个 `String` 当作一个字符串值。接收方需要 JSON 文档时可以直接传 `body`。第三行是解码失败的路径。`1e400` 符合 JSON 的数字语法，超出了 `Int` 的表示范围。

## 哪一层负责检查

| 需要表达的内容 | 写法 | 检查时机 |
| --- | --- | --- |
| 固定的事件、请求体、测试输入 | `json {"x": 1}` 或 `json [true, null]` | 编译期检查 JSON 语法和重复键 |
| 运行时收到的文本 | `try json.validate(text)` | 运行时检查整份文档的语法 |
| 有字段、类型和构造约束的数据 | `try json.decode[T](text)` | 运行时按 `T` 的解码契约检查，失败可取路径 |
| 含有程序变量的报文 | `try json.encode(value)` | 运行时按值的编码契约序列化 |
| 非法输入样本或需要保留外部空白的报文 | 普通字符串或原始输入 | 由消费方决定如何处理 |

`const`、局部变量和 `String` 字段的默认值都可以使用字面量。`let xs: Array[Int] = json [1, 2]` 会报类型错误。对象中不能直接写变量、函数调用或字符串插值。`json {"id": "id"}` 里的两个 `id` 都是固定文本。

## 拼写与布局

- 统一在 `json` 和左括号之间写一个空格。顶层只能是对象或数组，内部允许所有 JSON 值。空对象 `json {}` 和空数组 `json []` 都合法。开括号后可以换行。
- `json` 仍然可以作标识符。`json.decode[T](text)` 是模块调用，`json[Int](4)` 可以是名为 `json` 的泛型函数调用。数组字面量需要空格，`json[1]` 不会被识别为数组字面量。`json{}` 能解析，`panda fmt` 会补上空格。
- JSON 内部使用双引号和 JSON 转义规则。键必须加引号，禁止注释、尾逗号、数字前导零和不配对的 UTF-16 代理项。`panda fmt` 可按成员和元素换行，保留字符串内容、转义写法、成员顺序和数字拼写。

## 重复键与相等

同一个对象中的键按解码后的名称去重。`json {"a": 1, "\u0061": 2}` 会在编译期报 `E0100 invalid JSON literal`。该诊断给出源文件范围，目前没有单独的重复键原因或 JSON 路径。

两个字面量的 `==` 比较遵循 `String` 规则。`json [ 1 ]` 与 `json [1]` 相等。`json [1]` 与 `json [1.0]`、`json ["a"]` 与 `json ["\u0061"]` 均不相等。交换对象成员的顺序也会改变结果。需要比较业务含义时，先解码，再比较所关心的字段。

## 当前实现的边界

从左括号到右括号的原文最多 16 MiB，含内部空白。每份字面量最多有 65,536 个值，包含根值，键名不计。根的深度为 0，最深的值在第 64 层。超出限制会在编译期被拒绝。

[窗口事件测试](../../sdk/gui/src/events_test.panda)展示了固定报文如何进入真实的业务判断。[程序与 JSON](programs.md#json)介绍编码、解码和输入验证。
