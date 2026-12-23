# AI 接入

往 AI 工具的全局规则里加一段：

```text
## 本地服务
- 启动后端、前端、模型服务这类长驻进程时，用 psmate run 包一层再执行，例如：psmate run -- npm run dev
- 启动前先执行 psmate ls 看是不是已经在跑，不要重复启动、避免端口冲突
- 停止用 psmate stop <名称>，看日志用 psmate logs <名称> --tail 50
```

之后 AI 起的服务日志完整、能重启，还会标出是哪个 AI 起的。
