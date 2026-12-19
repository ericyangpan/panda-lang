# 外部效果

## 函数契约 · 已确认

没有 `uses` 的函数不能依赖未声明的外部状态。没有外部效果、可变接收者、可变参数或其他可观察修改的函数受纯函数约束。纯函数内部可以使用局部 `mut`、构造新值和分配内存。

```panda
fn expired?(deadline: Time, now: Time) -> Bool
  deadline < now

fn expired_now?(deadline: Time) -> Bool
  uses Clock

  expired?(deadline, do clock.now())
```

当前时间即使只读，也属于外部效果。把时间作为普通值参数传给 `expired?`，同一组输入就可以直接用于测试。其他外部效果包括读写文件、网络、控制台、环境变量、非确定性随机源和共享可变状态。

`uses` 位于函数体开头，属于签名。声明给出该函数可能使用的能力上限。`do` 只标记直接调用的外部交互。纯调用不能加 `do`。修改局部绑定、`mut` 实参或接收者本身无需 `do`。

| 调用示意 | 授予的权限 |
| --- | --- |
| `sum(items)` | 读取普通参数 |
| `items.sort!()` | 修改接收者 |
| `do clock.now()` | 读取时钟 |
| `do connection.refresh!()` | 修改接收者并使用相应外部能力 |

`do` 不代表异步或错误传播。纯函数可以失败，外部调用也可以成功返回而没有可恢复错误。两者的组合见[错误处理](errors.md)。

## 组合与检查 · 已确认

```panda
effects Storage = FileSystem.Read, FileSystem.Write
effects Backup = Storage, Clock

fn backup(source: Path, target: Path)
  fails FileError
  uses Backup

  data = try do file.read(source)
  stamped = stamp(data, do clock.now())
  try do file.write(target, stamped)
```

这里假定 `stamp` 是纯函数。文件函数均声明 `fails FileError`，写入成功时产生 `Unit`。

- 逗号组合效果集合。别名递归展开、去重，顺序不影响含义。
- 调用所需的外部效果必须包含在调用者声明的集合内，包括经由其他函数间接引入的效果。
- 缺少 `do` 与缺少 `uses` 是两个独立错误。调用者已获 `Network` 权限时，纯调用变为网络调用依然需要改写调用处。
- `do` 只能显示是否存在外部效果。已有外部调用新增其他能力时，审查工具需要比较展开后的集合。
- 处理失败不会撤销已发生的外部交互，也不会消除调用所需的权限。

## 约束与工具 · 草案

脚本顶层由隐式入口承载，推断入口效果。具名函数仍须显式声明。效果检查需拒绝别名循环，报告未使用的能力，并区分声明上限与实现实际所需的集合。扩大声明、扩大别名或改动其他调用者都属于需要审查的修改。

效果声明描述能力类别。可读文件路径、可访问主机等运行权限由实际宿主控制。声明 `Network` 本身不能证明目标地址获准，也无法证明发出的内容符合调用者意图。

## 待定

- 标准效果的粒度、用户定义效果和模块权限上限。
- 闭包、泛型和高阶函数的效果传播。一个纯回调传给 `map` 时不能无故增加网络权限。一个联网回调则需要显式传播权限，或由只接受纯回调的 API 拒绝。
- 嵌套和链式调用时 `do` 的精确优先级，以及异步、外部函数接口与不可恢复错误的建模。
