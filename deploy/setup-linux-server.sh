#!/usr/bin/env bash
set -euo pipefail

# LiteDesk Linux 小服务器一键初始化脚本（支持 Ubuntu / Debian）
# 用法：sudo ./setup-linux-server.sh <服务器公网IP>

PUBLIC_IP="${1:-}"
if [[ -z "$PUBLIC_IP" ]]; then
  echo "用法: sudo $0 <你的服务器公网IP>"
  exit 1
fi

INSTALL_DIR="/opt/litedesk"
SERVER_TOKEN="$(openssl rand -hex 16)"
TURN_SECRET="$(openssl rand -hex 24)"

echo "[1/4] 安装 coturn..."
apt-get update -y
apt-get install -y coturn openssl

echo "[2/4] 写入 coturn 配置 (/etc/turnserver.conf)..."
cat > /etc/turnserver.conf <<EOF
listening-port=3478
fingerprint
lt-cred-mech
use-auth-secret
static-auth-secret=${TURN_SECRET}
realm=litedesk.local
min-port=49152
max-port=49252
external-ip=${PUBLIC_IP}
no-multicast-peers
denied-peer-ip=10.0.0.0-10.255.255.255
denied-peer-ip=172.16.0.0-172.31.255.255
denied-peer-ip=192.168.0.0-192.168.255.255
denied-peer-ip=127.0.0.0-127.255.255.255
denied-peer-ip=::1
simple-log
no-cli
EOF

sed -i 's/#TURNSERVER_ENABLED=1/TURNSERVER_ENABLED=1/' /etc/default/coturn 2>/dev/null || true
systemctl enable coturn
systemctl restart coturn

echo "[3/4] 创建 LiteDesk 配置 (${INSTALL_DIR}/litedesk-server.toml)..."
mkdir -p "${INSTALL_DIR}/certs"
cat > "${INSTALL_DIR}/litedesk-server.toml" <<EOF
listen = "0.0.0.0:9443"
public_host = "${PUBLIC_IP}"
server_token = "${SERVER_TOKEN}"
plain_ws = false
cert_path = "${INSTALL_DIR}/certs/server.crt"
key_path = "${INSTALL_DIR}/certs/server.key"
stun_urls = ["stun:stun.miwifi.com:3478", "stun:stun.qq.com:3478"]
turn_port = 3478
turn_secret = "${TURN_SECRET}"
turn_ttl_secs = 43200
EOF

echo "[4/4] 创建 systemd 服务 (/etc/systemd/system/litedesk-server.service)..."
cat > /etc/systemd/system/litedesk-server.service <<EOF
[Unit]
Description=LiteDesk Signaling Server
After=network-online.target coturn.service
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=${INSTALL_DIR}
ExecStart=${INSTALL_DIR}/litedesk-server --config ${INSTALL_DIR}/litedesk-server.toml
Restart=always
RestartSec=3
Environment=RUST_LOG=litedesk_server=info

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
echo ""
echo "============================================================"
echo "初始化完成！请把编译好的 litedesk-server 上传到 ${INSTALL_DIR}/litedesk-server"
echo "然后执行："
echo "  chmod +x ${INSTALL_DIR}/litedesk-server"
echo "  systemctl enable --now litedesk-server"
echo "  journalctl -u litedesk-server -n 30  # 查看 TLS 证书 SHA-256 指纹"
echo ""
echo "请妥善保存生成的 server_token："
echo "  ${SERVER_TOKEN}"
echo ""
echo "请确保云厂商安全组已放行："
echo "  TCP 9443         (WSS 信令)"
echo "  TCP/UDP 3478     (STUN/TURN)"
echo "  UDP 49152-49252  (TURN 中继媒体端口)"
echo "============================================================"
