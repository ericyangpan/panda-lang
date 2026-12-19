# 值、绑定与调用

## 默认值语义与可变性 · 已确认

Panda 采用静态强类型和局部类型推断。普通绑定默认不可变。赋值给新绑定会产生逻辑上独立的值，物理存储可以共享。

```panda
original = [3, 1, 2]
mut sorted = original
sorted.sort!()
```

调用后 `original` 仍为 `[3, 1, 2]`，`sorted` 为 `[1, 2, 3]`。没有 `mut` 的绑定不能重新赋值，不能修改字段，也不能向调用者授予可变访问权。

`mut` 声明权限，不承诺一定发生写入。编译器可以提示删除未使用的权限。实现是否需要复制见[内存模型](memory.md)。

## 数据与行为 · 已确认

`type` 描述数据，`extend` 定义方法，`fn` 定义操作。类型体中不定义方法，扩展不增加存储字段。

```panda
type Rectangle
  width: Int
  height: Int

extend Rectangle
  fn area() -> Int
    @width * @height

  fn square?() -> Bool
    @width == @height

  fn scale!(factor: Int)
    @width *= factor
    @height *= factor
```

`@` 表示当前接收者。字段写作 `@width`，方法写作 `@area()`，传递接收者本身可以写 `measure(@)`。裸标识符不会在查找失败后自动解析为接收者字段。没有 `self` 或 `this` 别名。

```panda
mut rect = Rectangle(3, 4)
before = rect.area()
rect.scale!(2)
after = rect.area()
```

`before` 为 12，`after` 为 48。读取 `rect.width` 只访问字段。计算写成 `rect.area()`，当前设计不引入 `prop`。

## 调用与修改权限 · 已确认

所有函数和方法调用都带括号，包括零参数谓词和可变方法。普通函数和方法各有一种公开调用方式，不提供把第一个实参自动改写成接收者的完整 UFCS。

| 声明示意 | 合法调用 | 含义 |
| --- | --- | --- |
| `fn length(text: String) -> Int` | `length(text)` | 普通值参数 |
| `fn swap(mut a: Int, mut b: Int)` | `swap(mut x, mut y)` | 两个实参均授予修改权限 |
| `fn square?() -> Bool` | `rect.square?()` | 判断接收者的状态 |
| `fn scale!(factor: Int)` | `rect.scale!(2)` | 允许修改接收者 |
| `fn transfer!(mut target: Account, amount: Money)` | `alice.transfer!(mut bob, amount)` | 允许修改接收者和指定实参 |

**`!` 是接收者的 `mut`。** 普通参数的修改权限要在声明处和调用处分别标明，接收者的修改权限由方法名末尾的 `!` 表达。重新赋值、字段赋值和复合赋值已经显式表达修改。

```panda
fn swap(mut a: Int, mut b: Int)
  previous = a
  a = b
  b = previous

mut x = 1
mut y = 2
swap(mut x, mut y)
```

下列情况应拒绝编译。

- 删除 `mut x = 1` 中的 `mut`，仍然调用 `swap(mut x, mut y)`。
- 保留可变绑定，调用处写成 `swap(x, y)`。
- 在只读方法中给 `@width` 赋值，或调用 `@scale!(2)`。
- 将 `rect.area()` 写成 `area(rect)`，且作用域中没有独立的 `area` 函数。

## 运算符 · 已确认

支持受限运算符重载。运算只依赖操作数，不得修改操作数、读写外部状态或改变语言控制流。运算可以创建新值，纯度本身不保证零分配。

## 运算符与扩展的细则 · 草案

```panda
type Vector2
  x: Int
  y: Int

extend Vector2
  fn +(other: Vector2) -> Vector2
    Vector2(@x + other.x, @y + other.y)
```

- 以 `fn` 定义语言预设的运算符。调用写成 `a + b`，不提供 `a.+(b)`。优先级和结合性由语言固定。
- `a += b` 复用 `+` 的语义，左侧位置只求值一次。由 `==` 派生 `!=`。不开放赋值、短路逻辑或调用语法的重载。
- 运算符实现应有唯一归属。外部扩展仅通过显式导入生效，不能覆盖已有实现，冲突由编译器报告。扩展不自动获得私有字段访问权。

## 待定

声明新绑定与重新赋值的作用域规则、遮蔽、方法引用、闭包捕获、构造参数、可见性、扩展冲突范围、索引读写和具体可重载运算符集合仍需定义。基础数据类型见[类型议题](types.md)。
