# WireGuard exit-gateway image for the E2E VPN routing topology (issue #248).
# Build context is this directory.
FROM alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc

# wireguard-tools brings wg + wg-quick; iptables provides the NAT/forward
# rules the entrypoint installs. The WireGuard data path is the host kernel
# module (netlink), so no userspace implementation is bundled.
RUN apk add --no-cache wireguard-tools iptables

COPY wg0.conf /etc/wireguard/wg0.conf
COPY entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

ENTRYPOINT ["/entrypoint.sh"]
