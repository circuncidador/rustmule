#!/usr/bin/env bash
# Checks a WSL2 machine before `docker compose up`.
#   bash scripts/wsl2-check.sh            # with ProtonVPN (docker-compose.yml)
#   bash scripts/wsl2-check.sh --novpn    # without VPN (docker-compose.novpn.yml)
set -uo pipefail
cd "$(dirname "$0")/.."
NOVPN=0
[ "${1:-}" = "--novpn" ] && NOVPN=1

ok()   { printf '  \033[32m✔\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m!\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✘\033[0m %s\n' "$*"; FAILED=1; }
FAILED=0

echo "rustmule · comprobación para WSL2"

if grep -qi microsoft /proc/version 2>/dev/null; then ok "WSL detectado"; else warn "No parece WSL (sigue valiendo en Linux)"; fi

if ! command -v docker >/dev/null 2>&1; then
  fail "docker no está instalado. Usa Docker Desktop con la integración WSL activada, o Docker Engine dentro de WSL."
elif ! docker info >/dev/null 2>&1; then
  fail "docker no responde: ¿Docker Desktop está abierto? Si usas Docker Engine en WSL: sudo service docker start, y tu usuario en el grupo docker."
else
  ok "docker responde"
  if docker compose version >/dev/null 2>&1; then ok "docker compose v2"; else fail "falta el plugin docker compose v2"; fi
fi

if [ "$NOVPN" = 1 ]; then
  ok "Modo sin VPN: no hace falta /dev/net/tun"
elif [ -c /dev/net/tun ]; then
  ok "/dev/net/tun existe (gluetun lo necesita)"
else
  warn "/dev/net/tun no existe en esta distro. Con Docker Desktop no importa; con Docker Engine en WSL prueba: sudo modprobe tun"
fi

case "$PWD" in
  /mnt/*) warn "El proyecto está en el disco de Windows ($PWD). Funciona, pero es lento y los permisos (0600) no se aplican. Mejor copiarlo a WSL: cp -r \"$PWD\" ~/rustmule && cd ~/rustmule" ;;
  *)      ok "Proyecto en el sistema de ficheros de WSL" ;;
esac

if [ ! -f .env ]; then
  cp .env.example .env
  warn "He creado .env a partir de .env.example"
fi
if [ "$NOVPN" = 1 ]; then
  warn "Modo sin VPN: tu IP real será visible para servidores y clientes"
  if docker info --format '{{.OperatingSystem}}' 2>/dev/null | grep -qi "docker desktop"; then
    ok "Docker Desktop: publica el 34423 directamente en Windows; con la redirección del router basta"
  else
    warn "Docker Engine dentro de WSL: el 34423 no llega desde el router hasta WSL por sí solo. Mira docs/AVANZADO.md > «Sin VPN en WSL2»"
  fi
elif grep -Eq '^PROTONVPN_WIREGUARD_PRIVATE_KEY=.+' .env; then
  ok "Clave WireGuard de ProtonVPN presente en .env"
else
  fail "Falta PROTONVPN_WIREGUARD_PRIVATE_KEY en .env (ProtonVPN → Downloads → WireGuard, con NAT-PMP activado)"
fi

mkdir -p data/config data/downloads/incoming data/downloads/temp
owner=$(stat -c %u data/downloads 2>/dev/null || echo "?")
if [ "$owner" = "1000" ]; then
  ok "data/ pertenece al uid 1000 (el usuario del contenedor)"
else
  warn "data/ pertenece al uid $owner; el contenedor escribe como 1000. Arreglando (pedirá sudo)…"
  if sudo chown -R 1000:1000 data; then ok "data/ ahora es del uid 1000"; else fail "no pude cambiar el dueño de data/"; fi
fi

echo
if [ "$FAILED" = 0 ]; then
  if [ "$NOVPN" = 1 ]; then
    echo "Listo. Arranca con:  docker compose -f docker-compose.novpn.yml up -d --build"
  else
    echo "Listo. Arranca con:  docker compose up -d --build"
  fi
else
  echo "Corrige lo marcado con ✘ y vuelve a ejecutar el script."
  exit 1
fi
