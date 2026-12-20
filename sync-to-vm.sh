#!/usr/bin/env bash
# 把本机仓库同步到 GCP VM，然后按需重启服务。
#   ./sync-to-vm.sh           只同步，不重启
#   ./sync-to-vm.sh --dev     同步 + 重启（调用 VM 上的 ~/agentary/dev.sh）
#   ./sync-to-vm.sh --prod    同步 + 重建镜像（改了 rust/ 源码、Dockerfile 或登录页时用）
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

VM="chen@34.180.83.53"
KEY="$HOME/.ssh/google_compute_engine"
SSH_OPTS=(-i "$KEY" -o StrictHostKeyChecking=accept-new -o ConnectTimeout=20)

# 只同步、不 --delete：VM 上有本机没有的运行期产物（日志、缓存、手工留下的目录），
# 加 --delete 会因删不掉非空目录而 rsync 失败（退出码 255），把整次同步搞挂。
rsync -az \
  -e "ssh ${SSH_OPTS[*]}" \
  --exclude node_modules --exclude .venv --exclude .next --exclude out \
  --exclude .git --exclude '*.apk' --exclude '.local-dev' \
  --exclude '.box-agent-scratch' --exclude '__pycache__' \
  --exclude rust/target --exclude desktop/target \
  --exclude android/build --exclude android/app/build \
  --exclude 'deploy.env' --exclude 'docker-compose.vm-dev.yml' \
  --exclude 'dev.sh' --exclude 'prod.sh' --exclude 'sync-to-vm.sh' \
  ./ "$VM:~/agentary/"

echo "[sync] 已同步到 $VM"

case "${1:-}" in
  --dev)  ssh "${SSH_OPTS[@]}" "$VM" 'cd ~/agentary && ./dev.sh' ;;
  --prod) ssh "${SSH_OPTS[@]}" "$VM" 'cd ~/agentary && ./prod.sh' ;;
  "")     ;;
  *)      echo "未知参数: $1" >&2; exit 2 ;;
esac
