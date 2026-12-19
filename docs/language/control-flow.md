# 表达式与控制流

## 产生值的路径 · 已确认

缩进界定代码块。函数体可以用最后一个表达式给出成功结果。显式 `return` 提前离开当前函数。`do` 只标记[外部效果调用](effects.md)，循环不使用 `do` 引入代码块。

```panda
fn absolute(x: Int) -> Int
  if x < 0
    0 - x
  else
    x
```

需要值的 `if` 必须覆盖条件为假的情况。`match` 必须穷尽被匹配类型的可能情况。所有正常完成的分支应有兼容的结果类型。

```panda
label = match status
  Pending -> "Waiting"
  Paid    -> "Paid"
  Failed  -> "Failed"
```

若 `status` 的类型新增 `Cancelled`，这个匹配应报告缺失分支。使用通配分支会把新情况一并纳入，适用于确实共享同一种处理方式的值。

## 循环结果 · 已确认

| 结构 | 主动结束 | 自然结束 |
| --- | --- | --- |
| `loop` | `break value` 产生结果，裸 `break` 产生 `Unit` | 没有自然结束条件 |
| `for item in items` | 同上 | 迭代器耗尽，包括集合为空 |
| `while condition` | 同上 | 条件为假，包括首次检查 |

普通 `for` 和 `while` 的结果为 `Unit`。需要通过 `break value` 返回具体值时，`for` 和 `while` 必须用 `else` 覆盖自然结束路径。`break` 跳过 `else`。`continue` 只进入下一轮。`return` 与向外传播的失败直接离开函数。

```panda
fn first_positive(values: Array[Int], fallback: Int) -> Int
  for value in values
    if value > 0
      break value
  else
    fallback
```

| 输入 | 结果 | 路径 |
| --- | --- | --- |
| `[0, 4, 9]`，兜底值 `7` | `4` | 首次命中后退出 |
| `[-1, 0]`，兜底值 `7` | `7` | 迭代器耗尽 |
| `[]`，兜底值 `7` | `7` | 未进入循环体 |

```panda
fn last_positive(values: Array[Int], fallback: Int) -> Int
  mut i = values.length()

  while i > 0
    i -= 1
    if values[i] > 0
      break values[i]
  else
    fallback
```

`else` 与循环头对齐。上例假设长度与索引用 `Int` 表示，未找到正数时返回传入的兜底值。循环体尾部的表达式不会自动作为结果，也不会产生隐式数组或 `Option`。所有可达的结果分支必须兼容。上例若改成 `break "found"` 并保留整数兜底值，应报告两个位置的类型冲突。

```panda
answer = loop
  candidate = do read_input()
  if candidate.valid?()
    break candidate
```

## 类型与迭代细则 · 草案

- `Unit` 表示正常完成且没有需要使用的结果。省略函数返回类型表示成功结果为 `Unit`。无 `else` 的 `if` 可用于只执行操作的场合。
- `Never` 表示控制流无法在当前位置正常继续。`return`、`fail`、`continue` 和 `break` 具有这种性质。`break x` 把 `x` 交给循环出口，循环自身可以有具体结果类型。
- 条件严格要求 `Bool`。赋值不提供右侧值，禁止链式赋值。
- 普通遍历只读。候选写法 `for mut item in items` 表示独占修改元素，`for item in take items` 表示消费集合。遍历中对集合结构的修改需受借用规则限制。
- 范围候选为半开区间 `0..10` 和闭区间 `0..=10`。索引、切片和遍历应采用一致的边界规则。

## 待定

嵌套循环的标签、独立块表达式、迭代协议及解构语法尚未确定。首版循环子集见 [0.1 目标](../compiler/wasm-mvp.md)。
