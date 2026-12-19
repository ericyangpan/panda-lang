# 工具链与 Agent 接口

**目标**是让开发者和 Agent 从同一次编译获得一致的类型、权限、失败和性能信息。以下命令、错误代码和 JSON 格式为草案，尚未实现。

## 统一 CLI

| 目标 | 候选命令 |
| --- | --- |
| 运行和构建 | `panda run`、`panda build --target wasm`、`panda build --target native` |
| 创建项目和管理依赖 | `panda new`、`panda add`、`panda remove`、`panda publish` |
| 常规验证 | `panda check`、`panda fmt`、`panda lint`、`panda test` |
| 开发与文档 | `panda doc`、`panda repl`、`panda lsp`、`panda explain` |
| 语义查询 | `panda inspect`、`panda refs`、`panda callers`、`panda impact` |
| 安全重构 | `panda rename`、`panda move`、`panda fix --safe` |
| 行为变化 | `panda diff --contracts`、`panda diff --effects` |
| 性能与覆盖 | `panda bench`、`panda coverage`、`panda run --profile memory` |

0.1 只以最小 `run` 路径为目标。后续命令应复用编译器的符号和类型信息。测试覆盖、实际分配和运行耗时需要测量数据。

## 可消费的诊断

假设 `sample.panda` 的第一行为 `print(7)`。顶层入口允许控制台效果，调用点仍缺少 `do`。候选 `panda check --json` 输出如下。

```json
{
  "version": 1,
  "code": "E0502",
  "severity": "error",
  "kind": "missing_effect_marker",
  "message": "Call to print requires do.",
  "primary": { "file": "sample.panda", "startByte": 0, "endByte": 5 },
  "requiredEffects": ["Console"],
  "suggestions": [
    {
      "applicability": "review",
      "edits": [
        { "file": "sample.panda", "startByte": 0, "endByte": 0, "text": "do " }
      ]
    }
  ]
}
```

源码范围用从零开始的 UTF-8 字节偏移，终点不包含在内。调用点、签名、原绑定和首次写入等关联位置应能独立定位。标识符与消息文本分离，调用方无需解析自然语言。多文件修改需要展示可审查的差异，并在应用前检查源版本。

| 诊断 | 需要提供的上下文 |
| --- | --- |
| 类型不匹配 | 实际类型、期望类型、约束来源和冲突分支 |
| 缺少修改权限 | 原绑定、参数声明、发生修改的调用 |
| 效果越界 | 直接调用、展开后的能力差集、传播链 |
| 未处理的失败 | 错误集合、未覆盖分支、传播或恢复选项 |
| 失败前写入 | 借入值、首次写入、之后仍可能失败的路径 |
| 可能复制 | 底层存储、保留旧值的使用点、可能的成本与证明状态 |

## 修复与审查边界

自动修复限于可证明不改变行为的编辑。新增 `mut`、`uses` 或 `fails`，放宽别名、忽略错误、修改失败处理策略均应提供建议和影响范围，不能由常规修复静默决定。缺少效果标记时，保留外部调用和移除该调用也是不同的设计选择。

契约比较应覆盖公开函数的成功类型、错误集合、可变参数和效果。即使一行调用没有变化，也需显示它引用的效果集合是否扩大。例如 `Storage` 新增 `Network` 时，要展开所有直接或间接使用 `Storage` 的声明。

## 性能证据

静态查询 `panda inspect normalize --memory` 可展示存储复用、潜在写时复制、额外回滚存储和未证明的约束。动态分析独立报告峰值内存、分配次数、实际复制字节与调用位置。静态未知必须标为未知，单次运行没有发生复制不能用来证明所有路径都零复制。
