#!/bin/sh
# Run all of Jasmine Cloud on one machine with /dev/kvm: the sandbox host and the
# public gateway, as the free community tier (no payments).
#
#   sudo DOMAIN=api.tryjasmine.dev FIREBASE_SA=/root/firebase-sa.json ./single-box.sh
#
# Point DOMAIN's DNS at this machine first (Caddy gets the TLS certificate), and open
# ports 80 and 443. Behind a tunnel (a machine at home), leave DOMAIN unset: the gateway then
# listens on :8080 for the tunnel, and NO_EGRESS=1 keeps sandbox traffic off your connection. The daemon listens only on 127.0.0.1, so only the gateway reaches it.
# Re-running is safe: the host key is kept in /etc/jasmine/host-key.
set -eu
: "${FIREBASE_SA:?path to a Firebase service-account JSON}"
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
[ -e /dev/kvm ] || { echo "no /dev/kvm: ask the provider to enable nested virtualization, or use bare metal" >&2; exit 1; }
HERE=$(cd "$(dirname "$0")" && pwd)

install -d -m 700 /etc/jasmine
[ -s /etc/jasmine/host-key ] || (umask 077 && openssl rand -hex 32 > /etc/jasmine/host-key)
HOST_KEY=$(cat /etc/jasmine/host-key)

HOST_KEY=$HOST_KEY LISTEN_IP=127.0.0.1 NO_EGRESS=${NO_EGRESS:-0} "$HERE/host.sh"
DOMAIN=${DOMAIN:-} HOSTS="local=http://127.0.0.1:7171" HOST_KEY=$HOST_KEY FIREBASE_SA=$FIREBASE_SA FREE=1 \
  STRIPE_SECRET_KEY= STRIPE_WEBHOOK_SECRET= "$HERE/gateway.sh"

echo
URL=${DOMAIN:+https://$DOMAIN}
echo "Jasmine Cloud (community tier) is up at ${URL:-http://127.0.0.1:8080; put a TLS tunnel in front}"
echo "Last step: build the site with NEXT_PUBLIC_CLOUD_API=${URL:-<tunnel URL>} NEXT_PUBLIC_CLOUD_FREE=1"
