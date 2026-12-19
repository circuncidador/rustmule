# rustmule

Cliente eD2k (la red de eMule) escrito en Rust, pensado para correr en Docker
y manejarse desde una interfaz web hecha con React + shadcn/ui.

```
┌──────────────────┐   REST + WebSocket   ┌──────────────────────┐   TCP 4661…   ┌───────────────┐
│ frontend (nginx) │ ───── /api ────────▶ │ backend (rustmuled)  │ ────────────▶ │ servidor eD2k │
│ Vite + shadcn    │                      │ axum · tokio         │ ◀──────────── │               │
└──────────────────┘                      │                      │   TCP 4662    └───────────────┘
      :3000                               │ ed2k-proto  (sans-IO)│ ◀──── otros clientes eD2k
                                          └──────────────────────┘
```

## Estado

**Fase 1 (lo que hay):**

- Protocolo eD2k completo para la parte cliente ⇄ servidor: paquetes (incluidos
  los comprimidos con zlib), tags antiguos y compactos, login, búsquedas con
  filtros (tipo, tamaño, extensión), páginas de resultados, oferta de
  ficheros compartidos, petición de fuentes, lista de servidores.
- Hash eD2k (MD4 por partes de 9 500 KiB, idéntico al de eMule), enlaces
  `ed2k://|file|…|/` y `ed2k://|server|…|/`, importación de `server.met`.
- Escucha en el puerto TCP de pares y responde al *Hello*: con eso el servidor
  te da **HighID** si el puerto está abierto.
- Motor con lista de servidores persistente, reconexión opcional, búsquedas en
  pestañas, cola de descargas (añadir, pausar, reanudar, cancelar) con fuentes
  que se vuelven a pedir cada 20 min, y compartidos con caché de hashes.
- API REST + WebSocket con eventos en tiempo real.
- Interfaz web: Servidores, Buscar, Transferencias, Compartidos; modo oscuro.

**Todavía no:**

- Transferencia de datos entre clientes (subidas y descargas de partes,
  ficheros `.part`, cola de subida, créditos). Es la fase 2; la cola y las
  fuentes ya están preparadas para ella.
- Kad, UDP de servidores, ofuscación de protocolo.
- Autenticación de la interfaz web. **Por eso el compose publica la web y la
  API solo en `127.0.0.1`.**

## Arranque rápido con Docker

Requisitos: Docker Desktop (Windows/macOS) o Docker Engine + Compose (Linux).

```bash
docker compose up -d --build
```

Abre <http://localhost:3000>, ve a **Servidores**, importa un `server.met`
actualizado (o añade un servidor a mano) y pulsa **Conectar**.

Los datos quedan en `./data`:

| Carpeta | Contenido |
|---|---|
| `data/config` | identidad (user hash), servidores, cola de descargas, caché de hashes |
| `data/incoming` | descargas terminadas; **todo lo que pongas aquí se comparte** |
| `data/temp` | descargas a medias (fase 2) |

Para compartir otras carpetas, móntalas en el servicio `backend` y añádelas a
`RUSTMULE_SHARED_DIRS` (hay un ejemplo comentado en `docker-compose.yml`).

### HighID

Para tener HighID, el puerto **4662/TCP** tiene que llegar desde Internet
hasta el contenedor:

1. Redirige 4662/TCP en el router hacia la IP de tu PC.
2. En Windows, permite el puerto en el firewall (Docker Desktop suele pedirlo
   la primera vez).
3. El compose ya publica `4662:4662/tcp`. Si cambias el puerto, cambia
   también `RUSTMULE_TCP_PORT` para que coincida.

Con LowID se puede buscar igual, pero menos gente podrá conectar contigo.

> En Linux, si `./data` lo crea Docker como root, el contenedor (uid 1000)
> no podrá escribir: `mkdir -p data && sudo chown -R 1000:1000 data`.

## Desarrollo

Necesitas Rust estable (≥ 1.85) y Node 22.

```bash
# Backend (API en :8080)
RUSTMULE_DATA_DIR=./data/config RUSTMULE_INCOMING_DIR=./data/incoming \
RUSTMULE_TEMP_DIR=./data/temp cargo run -p rustmuled

# Frontend (Vite en :5173, hace proxy de /api a :8080)
cd frontend && npm install && npm run dev
```

En PowerShell, las variables se ponen así:
`$env:RUSTMULE_DATA_DIR="./data/config"; cargo run -p rustmuled`.

Para probar la interfaz sin tocar la red real hay un servidor eD2k falso:

```bash
python3 scripts/fake_server.py            # 127.0.0.1:4661
RUSTMULE_SERVERS=127.0.0.1:4661 cargo run -p rustmuled
```

Calidad:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # incluye un test de extremo a extremo con servidor falso
cd frontend && npx oxlint src && npm run build
```

## Configuración del backend

| Variable | Por defecto | Qué hace |
|---|---|---|
| `RUSTMULE_NICK` | `rustmule` | Nick que ven servidores y clientes |
| `RUSTMULE_TCP_PORT` | `4662` | Puerto de pares (HighID) |
| `RUSTMULE_UDP_PORT` | `4672` | Reservado para Kad |
| `RUSTMULE_API_ADDR` | `0.0.0.0:8080` | Dónde escucha la API |
| `RUSTMULE_CORS_ORIGIN` | — | Origen permitido si sirves el frontal en otro dominio (`*` para cualquiera) |
| `RUSTMULE_DATA_DIR` | `/data/config` | Estado persistente |
| `RUSTMULE_INCOMING_DIR` | `/data/incoming` | Descargas completas (compartidas) |
| `RUSTMULE_TEMP_DIR` | `/data/temp` | Descargas en curso |
| `RUSTMULE_SHARED_DIRS` | — | Carpetas extra compartidas, separadas por comas |
| `RUSTMULE_SERVERS` | — | Servidores iniciales `host:puerto`, separados por comas |
| `RUSTMULE_AUTO_CONNECT` | `false` | Conectar al arrancar y reconectar si se cae |
| `RUST_LOG` | `info` | Nivel de log (`debug` muestra el tráfico de pares) |

El frontal acepta `RUSTMULE_BACKEND` (URL del backend para nginx) y, en
desarrollo, `VITE_API_URL` si la API no está en el mismo origen.

## API

Todo cuelga de `/api`. Los errores devuelven `{"error": "…"}`.

| Método | Ruta | |
|---|---|---|
| GET | `/status` | Estado general y de la conexión |
| GET · POST | `/servers` | Listar · añadir `{host, port, name?}` |
| DELETE | `/servers/{id}` | Quitar (`id` = `host:puerto`) |
| POST | `/servers/import` | Cuerpo binario: un `server.met` |
| POST | `/servers/{id}/connect` · `/connect` · `/disconnect` | Conexión |
| GET | `/server-messages` | Mensajes del servidor |
| POST | `/searches` | `{text, fileType?, minSize?, maxSize?, extension?}` → `{id}` |
| GET | `/searches/{id}` | Resultados |
| POST | `/searches/{id}/more` | Siguiente página |
| GET · POST | `/downloads` | Listar · añadir `{link}` o `{hash, name, size}` |
| DELETE | `/downloads/{hash}` | Cancelar |
| POST | `/downloads/{hash}/pause` · `/resume` | Pausar · reanudar |
| GET | `/shared` · POST `/shared/rescan` | Compartidos |
| GET | `/ws` | WebSocket de eventos (`status`, `serversChanged`, `searchUpdated`, `downloadsChanged`, …) |

## Estructura

```
crates/
  ed2k-proto/     protocolo sin E/S: codec, tags, mensajes, hash, enlaces, server.met
  rustmule-core/  motor: conexión al servidor, búsquedas, cola, compartidos, escucha de pares
  rustmuled/      binario: axum (REST + WebSocket) y arranque
frontend/         Vite + React + TypeScript + Tailwind v4 + shadcn/ui + TanStack Query
scripts/          servidor eD2k falso para pruebas
```

El código Rust sigue las reglas de
[rust-skills](https://github.com/leonardomso/rust-skills): `thiserror` en las
librerías y `anyhow` en el binario, nada de `unwrap` en producción, lectura de
red con comprobación de límites (un paquete malicioso no puede tumbar el
proceso ni reservar memoria sin límite), canales acotados, ningún lock
retenido a través de un `.await`, y lints de clippy en el workspace.

Los componentes de `frontend/src/components/ui` son los de shadcn/ui (estilo
new-york). `components.json` está configurado, así que puedes añadir más con
`npx shadcn@latest add <componente>`.

## Hoja de ruta

1. **Fase 2 – transferencias:** protocolo entre clientes (`OP_REQUESTFILENAME`,
   `OP_SETREQFILEID`, `OP_STARTUPLOADREQ`, `OP_REQUESTPARTS`, `OP_SENDINGPART`,
   paquetes comprimidos), ficheros `.part` + `.part.met`, verificación por
   partes con el hashset, cola de subida y créditos, conexiones *callback*
   para fuentes LowID.
2. **Fase 3 – red:** UDP de servidores (búsquedas globales, fuentes), Kad 2.0,
   ofuscación.
3. **Interfaz:** login, estadísticas y gráficas de velocidad, categorías,
   vista previa.

## Licencia

GPL-3.0-or-later, como eMule.
