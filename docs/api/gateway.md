# 模型渠道网关（`/api/v2/gateway/*`）

桌面端与 Android 共享 `~/.agentary/desktop/gateway.json`；Android 通过 Server 的只读接口查看同一份配置，不转发模型请求。

## `GET /api/v2/gateway/config`

鉴权：与其它用户接口相同的 `Authorization: Bearer <user access token>`。

返回 `gateway.json` 的公开字段（**不含** API key、渠道凭据）：

```json
{
  "port": 18832,
  "providers": {
    "trae": {
      "enabledModels": ["deepseek-v4.1-flash-1214"],
      "catalogFetchedAt": 1797995257000,
      "accounts": [
        { "id": "trae-10c18722", "nickname": "198******85", "region": null, "disabled": false, "coolUntil": null, "cooling": false }
      ]
    },
    "raccoon": { "...": "..." },
    "workbuddy": { "...": "..." }
  }
}
```

字段说明：

- `enabledModels`：白名单（有序）。网关的 `/v1/models` 与请求校验都只认这份列表。
- `accounts`：账号顺序即降级顺序；`coolUntil` 为 epoch 毫秒，`cooling` 表示当前是否在冷却中。
- `catalogFetchedAt`：模型清单最近一次手动刷新时间（不做定时刷新）。

文件不存在时返回 `{"port":18832,"providers":{}}`。配置读取失败返回 500，`detail` 为错误信息。

## `GET /api/v2/gateway/status`

返回同一份配置的摘要：端口、各渠道白名单数量与账号数、上次刷新时间。不包含凭据。
