# rustmule en Docker

Esta guía explica cómo poner rustmule en marcha con Docker en un PC, un
servidor, un NAS o una Raspberry Pi, de principio a fin, y qué hace cada
variable de entorno. Si solo quieres usarlo en Windows o en el móvil, no
necesitas Docker: sigue el [README](../README.md).

Hay dos formas de montarlo:

- **Con VPN (recomendado).** Todo el tráfico de eMule sale por un túnel de
  ProtonVPN y, si el túnel se cae, rustmule se queda sin red (*kill switch*).
  Servidores y demás usuarios ven la IP de la VPN, no la tuya. No hace falta
  abrir puertos en el router.
- **Sin VPN.** Más sencillo, pero los demás ven tu IP real. Para tener HighID
  hay que abrir un puerto en el router.

En las dos, las conexiones van cifradas (ofuscación obligatoria) y la web solo
escucha en tu propio equipo.

## Contenido

- [Cómo está montado](#cómo-está-montado)
- [Requisitos](#requisitos)
- [Paso a paso con VPN](#paso-a-paso-con-vpn)
- [Paso a paso sin VPN](#paso-a-paso-sin-vpn)
- [Imágenes publicadas o compilar en tu equipo](#imágenes-publicadas-o-compilar-en-tu-equipo)
- [Variables de entorno](#variables-de-entorno)
  - [Dónde se ponen y cuál gana](#dónde-se-ponen-y-cuál-gana)
  - [Fichero .env](#fichero-env)
  - [Backend: red y puertos](#backend-red-y-puertos)
  - [Backend: seguridad y privacidad](#backend-seguridad-y-privacidad)
  - [Backend: compartir, subidas y conexiones](#backend-compartir-subidas-y-conexiones)
  - [Backend: carpetas](#backend-carpetas)
  - [Backend: API y acceso a la web](#backend-api-y-acceso-a-la-web)
  - [Backend: registros](#backend-registros)
  - [Variables que no sirven en Docker](#variables-que-no-sirven-en-docker)
  - [Frontend](#frontend)
  - [gluetun y Tailscale](#gluetun-y-tailscale)
- [Carpetas y datos](#carpetas-y-datos)
- [Acceso desde otros dispositivos](#acceso-desde-otros-dispositivos)
- [Actualizar, ver los logs, copias de seguridad y desinstalar](#actualizar-ver-los-logs-copias-de-seguridad-y-desinstalar)
- [Qué protege el contenedor](#qué-protege-el-contenedor)
- [Windows con WSL2](#windows-con-wsl2)
- [NAS y gestores de contenedores](#nas-y-gestores-de-contenedores)
- [Problemas frecuentes](#problemas-frecuentes)

## Cómo está montado

```
                      tu equipo                                  internet
 ┌────────────────────────────────────────────────────────┐
 │ navegador ──127.0.0.1:3000──▶ frontend (nginx)          │
 │                                   │ /api                │
 │                                   ▼                     │
 │            ┌───────── gluetun (VPN + cortafuegos) ──────┼──▶ ProtonVPN ──▶ red eD2k / Kad
 │            │  backend (rustmuled) comparte su red       │       (puerto reenviado)
 │            └────────────────────────────────────────────┤
 │ ./data ◀── configuración, descargas a medias y completas│
 └────────────────────────────────────────────────────────┘
```

| Contenedor | Imagen | Qué hace |
|---|---|---|
| `gluetun` | `qmcgaw/gluetun:v3` | Abre el túnel de ProtonVPN, bloquea todo lo que no vaya por él y pide a Proton un **puerto reenviado** (para el HighID). Solo en el modo con VPN |
| `backend` | `ghcr.io/circuncidador/rustmule` | El motor de rustmule (`rustmuled`): servidores, Kad, descargas, subidas y la API. Con VPN **no tiene red propia**: usa la de gluetun |
| `frontend` | `ghcr.io/circuncidador/rustmule-web` | La web, servida por nginx, que pasa las peticiones `/api` al backend |
| `tailscale` | `tailscale/tailscale` | Opcional y apagado: publica la web en tu red Tailscale |

Puertos:

| Puerto | Dónde | Para qué |
|---|---|---|
| `3000` | `127.0.0.1` del equipo | La web. Ábrela en <http://localhost:3000> |
| `8080` | `127.0.0.1` del equipo | La API del backend, directa (no hace falta para usar la web) |
| `34423/tcp` | Solo sin VPN, abierto al exterior | Otros usuarios se conectan a ti (HighID). Con VPN se usa el puerto que da Proton |
| `42336/udp` | Solo sin VPN, abierto al exterior | Kad y búsqueda global |

## Requisitos

- **Docker** con Compose v2 (`docker compose`, con espacio): Docker Desktop en
  Windows o macOS, o Docker Engine en Linux. Compruébalo con
  `docker compose version`.
- **El código de rustmule**, que trae los ficheros de Compose:
  ```bash
  git clone https://github.com/circuncidador/rustmule.git
  cd rustmule
  ```
  Sin git: en la página del repositorio, **Code → Download ZIP**, y
  descomprímelo.
- **Con VPN:** una cuenta **de pago** de ProtonVPN. La gratuita no permite
  *port forwarding* y te quedarías con LowID.
- **Sin VPN:** poder abrir puertos en tu router.
- **Arquitectura:** las imágenes publicadas son para **amd64** (PC y la
  mayoría de servidores y NAS) y **arm64** (Raspberry Pi 4 o 5 con sistema de
  64 bits, Mac con Apple Silicon). En otras, compila tú las imágenes.
- Espacio para tus descargas y, si compilas, unos 2 GB más.

## Paso a paso con VPN

**1. Saca la clave de WireGuard de ProtonVPN.** En la web de Proton, entra en
**Downloads → WireGuard configuration**. Ponle un nombre, marca **NAT-PMP (Port
Forwarding)**, elige un servidor con P2P y pulsa **Create**. En el texto que
aparece, copia el valor de `PrivateKey` (sin `PrivateKey =`).

> Esa clave es como una contraseña: no la pegues en ningún chat ni foro, ni la
> subas a ningún repositorio.

**2. Crea el fichero `.env`** a partir de la plantilla y pon la clave:

```bash
cp .env.example .env
nano .env            # o el editor que uses
```

```ini
PROTONVPN_WIREGUARD_PRIVATE_KEY=la_clave_que_copiaste
PROTONVPN_COUNTRIES=Switzerland,Netherlands
```

`.env` no se sube a git (está en `.gitignore`). Más abajo están
[todas las variables](#fichero-env) que admite.

**3. En Linux, crea la carpeta de datos con el dueño correcto.** El backend
corre como el usuario 1000, sin privilegios. Si Docker crea `./data` por su
cuenta, la crea como root y rustmule no podrá guardar nada:

```bash
mkdir -p data/config data/downloads
sudo chown -R 1000:1000 data
```

En Docker Desktop (Windows y macOS) no hace falta.

**4. Arranca.** Con las imágenes ya publicadas, que es lo más rápido:

```bash
docker compose -f docker-compose.yml -f docker-compose.images.yml up -d
```

O compilándolas en tu equipo (tarda unos minutos la primera vez):

```bash
docker compose up -d --build
```

**5. Comprueba que el túnel funciona:**

```bash
docker compose ps                                                  # los tres en «running»; gluetun «healthy»
docker compose logs gluetun | grep -iE "port forward|public ip"    # IP de la VPN y puerto reenviado
docker compose exec backend cat /gluetun-state/forwarded_port       # el puerto que usa rustmule
```

**6. Abre la web** en <http://localhost:3000>. El **escudo verde** de la
cabecera indica que el túnel está activo y la ofuscación es obligatoria. En
**Seguridad** debe salir `tun0` activo y el puerto de la VPN.

**7. Conéctate a la red:**

- **Servidores → Importar** un `server.met` actualizado (o pon servidores en
  `RUSTMULE_SERVERS`) y pulsa **Conectar**.
- **Kad**: pulsa importar `nodes.dat`; la dirección ya viene puesta.

Listo. Para probar el *kill switch*: `docker compose stop gluetun`, y rustmule
se queda sin red. `docker compose start gluetun` lo devuelve.

## Paso a paso sin VPN

Los servidores y los demás usuarios verán tu IP real. Las conexiones siguen
cifradas y el resto de protecciones siguen activas.

1. **Abre en el router** el puerto **34423 TCP** y el **42336 UDP** hacia la
   IP de tu equipo. El TCP es el que da HighID; sin él funciona, pero con
   LowID. Si tu router tiene UPnP, lee la nota de abajo.
2. En Linux, prepara la carpeta de datos como en el
   [paso 3 de la VPN](#paso-a-paso-con-vpn).
3. Arranca:
   ```bash
   docker compose -f docker-compose.novpn.yml -f docker-compose.images.yml up -d
   # o compilando: docker compose -f docker-compose.novpn.yml up -d --build
   ```
4. Abre <http://localhost:3000> y conéctate como en el paso 7.

En este modo no hace falta `.env`, salvo para `RUSTMULE_SERVERS`, `TZ` o
`RUSTMULE_VERSION`.

> **UPnP en Docker.** La opción **Abrir los puertos con UPnP** no funciona
> en la red normal de Docker: la búsqueda del router no sale del contenedor.
> Solo funcionaría con `network_mode: host` en el backend, que lo saca del
> aislamiento de red de Docker y cambia cómo se llega a la web. Abre el
> puerto a mano en el router.

## Imágenes publicadas o compilar en tu equipo

Cada versión de rustmule publica dos imágenes en GitHub Packages, para amd64 y
arm64:

| Imagen | Contenido |
|---|---|
| `ghcr.io/circuncidador/rustmule` | backend (`rustmuled`) |
| `ghcr.io/circuncidador/rustmule-web` | web (nginx) |

Etiquetas: la versión exacta (`0.6.0`), la serie (`0.6`, que recibe las
correcciones) y `latest`. Docker elige solo la arquitectura de tu equipo.

- **Usarlas:** añade `-f docker-compose.images.yml` detrás del compose que uses
  (con o sin VPN). Para fijar una versión, pon `RUSTMULE_VERSION=0.6.0` en
  `.env`; sin ella, se usa la última.
- **Compilar:** `docker compose up -d --build`. Compila el backend en Rust y la
  web en Node dentro de Docker; no necesitas instalar nada más.

## Variables de entorno

### Dónde se ponen y cuál gana

Hay dos sitios:

- **`.env`**, junto a los `docker-compose*.yml`. Docker Compose lo lee solo y
  sustituye sus valores en el compose (`${PROTONVPN_COUNTRIES}`, etc.). Solo
  llegan a los contenedores las variables que el compose usa: las de la tabla
  de [Fichero .env](#fichero-env).
- **El bloque `environment:`** de cada servicio en el compose. Para usar una
  variable del backend que no está en el compose, añádela ahí:
  ```yaml
  backend:
    environment:
      RUSTMULE_NICK: minick
      RUSTMULE_UPLOAD_LIMIT: "100"
  ```
  Si quieres darle el valor desde `.env`, escribe
  `RUSTMULE_NICK: ${RUSTMULE_NICK:-}` y pon `RUSTMULE_NICK=minick` en `.env`.

Después de cambiar cualquiera, aplica los cambios con el mismo comando de
arranque (`docker compose … up -d`): Compose recrea los contenedores
afectados. Tus datos no se tocan.

**Variables y página Configuración.** La mayoría de ajustes también se
cambian desde **Configuración** en la web, y se guardan en
`data/config/settings.json`. El orden es:

1. Si la variable está definida (y no vacía), **gana siempre** y el ajuste sale
   **con candado** en la web: no se puede cambiar desde el navegador. Así la
   política de seguridad del compose no se puede rebajar desde la web.
2. Si no, vale lo guardado desde la web.
3. Si nunca se cambió, el valor por defecto.

Para manejar un ajuste desde la web, quita su variable del compose. En las
tablas, la columna **Web** dice qué ajuste de Configuración bloquea; «—»
significa que no tiene equivalente en la web.

**Formato de los valores:**

- **Sí/no:** `true`, `1`, `yes` u `on` es «sí». **Cualquier otra cosa** es «no»
  (`false`, `0`, `off`…). Una variable vacía cuenta como no definida.
- **Números:** si no se puede leer como número, se ignora y queda el valor por
  defecto. Los rangos que se indican son los que acepta la web; sal de ellos
  bajo tu responsabilidad.
- **Listas:** separadas por comas; los espacios alrededor dan igual.
- En YAML, pon entre comillas los números y los sí/no (`"100"`, `"true"`).

### Fichero .env

Las lee Docker Compose y las pasa a los contenedores. Plantilla:
[`.env.example`](../.env.example).

| Variable | Por defecto | Efecto |
|---|---|---|
| `PROTONVPN_WIREGUARD_PRIVATE_KEY` | — (**obligatoria con VPN**) | Clave privada de WireGuard de Proton. Sin ella, el compose con VPN no arranca y lo dice |
| `PROTONVPN_COUNTRIES` | `Switzerland,Netherlands` | Países de los servidores de Proton entre los que elige gluetun, en inglés y separados por comas. Solo se usan los que permiten P2P y port forwarding |
| `WIREGUARD_MTU` | `1420` | Tamaño máximo de paquete del túnel. Bájalo a `1280` si la VPN conecta pero las transferencias se quedan paradas (pasa en algunos routers y en WSL2) |
| `RUSTMULE_SERVERS` | — | Servidores eD2k que se añaden a la lista, `host:puerto` separados por comas (`45.82.80.155:5687,…`). Se añaden en cada arranque si no están; los que borres en la web vuelven al reiniciar mientras sigan aquí |
| `TZ` | `Europe/Madrid` | Zona horaria de gluetun (horas de sus logs) |
| `RUSTMULE_VERSION` | `latest` | Solo con `docker-compose.images.yml`: versión de las imágenes que se descargan (`0.6.0`, o `0.6` para recibir sus correcciones) |
| `TS_AUTHKEY` | — | Solo con el perfil `tailscale`: clave para que el contenedor entre en tu red Tailscale. Ver [Tailscale](#con-tailscale-desde-fuera-de-casa) |

### Backend: red y puertos

«Por defecto» es el valor que tiene **en Docker**, sea el de la imagen o el de
`docker-compose.yml`. Entre paréntesis, el del programa fuera de Docker, si es
otro.

| Variable | Por defecto | Web | Efecto |
|---|---|---|---|
| `RUSTMULE_TCP_PORT` | `34423` (`4662`) | Puerto | Puerto TCP por el que te llaman los demás usuarios. Tiene que estar abierto en el router para tener HighID. Desde 1024. Con `RUSTMULE_PORT_FILE` no se usa: manda el puerto de la VPN |
| `RUSTMULE_UDP_PORT` | `42336` (`4672`) | — | Puerto UDP de Kad y de la búsqueda global. Como rustmule solo pregunta (no recibe peticiones de Kad), funciona aunque no esté abierto |
| `RUSTMULE_SERVERS` | — | — | Ver [Fichero .env](#fichero-env) |
| `RUSTMULE_AUTO_CONNECT` | `false` | Conectar al arrancar | `true`: al arrancar se conecta al primer servidor de la lista y, si se cae la conexión, reconecta solo |
| `RUSTMULE_KAD` | `true` | Kad | Usar la red Kad (sin servidores) para buscar y encontrar fuentes. Solo como cliente y solo cifrado |
| `RUSTMULE_PORT_FILE` | `/gluetun-state/forwarded_port` con VPN · — sin VPN | Puerto (bloqueado) | Fichero del que leer el puerto que reenvía la VPN; gluetun lo escribe. rustmule lo vigila: si Proton cambia el puerto, cambia el suyo y vuelve a entrar en el servidor para que lo sepa. También bloquea UPnP |
| `RUSTMULE_UPNP` | `false` | Abrir los puertos con UPnP | Pedir al router que abra el puerto TCP y el UDP de Kad. Con VPN no tiene efecto y queda bloqueada (abriría tu router fuera del túnel). En Docker, ver la [nota de UPnP](#paso-a-paso-sin-vpn) |

### Backend: seguridad y privacidad

| Variable | Por defecto | Web | Efecto |
|---|---|---|---|
| `RUSTMULE_OBFUSCATION` | `required` | Ofuscación | `required`: solo conexiones cifradas, con servidores y usuarios; los que no cifran se descartan. `preferred`: cifra cuando el otro puede y, si no, conecta en claro (más fuentes, menos privacidad). Cualquier otro valor cuenta como `required`. El compose la fija en `required` |
| `RUSTMULE_REQUIRE_INTERFACE` | `tun0` con VPN · — sin VPN | — | Nombre de la interfaz de red que tiene que existir para enviar **cualquier** cosa a la red eD2k o Kad. Si el túnel cae, rustmule bloquea todo y lo avisa en Seguridad y en el log, además del cortafuegos de gluetun. También bloquea UPnP |
| `RUSTMULE_ROTATE_USERHASH` | `true` | Identidad nueva en cada arranque | `true`: un *user hash* nuevo en cada arranque, para que no te puedan seguir de una sesión a otra aunque cambie la IP. `false`: siempre el mismo, guardado en `data/config/identity.json` (los demás usuarios te reconocen entre sesiones). El cambio se aplica al reiniciar |
| `RUSTMULE_ALLOW_PRIVATE_PEERS` | `false` | — | `true`: acepta servidores y usuarios con direcciones privadas o locales (`192.168.x.x`, `10.x.x.x`, `127.0.0.1`…). Solo para pruebas con un servidor propio; en uso normal, déjala en `false` |

Además, si pones un `ipfilter.dat` (formato de eMule o lista P2P) en
`data/config`, rustmule no se conecta a las IPs que contenga. Se lee al
arrancar.

### Backend: compartir, subidas y conexiones

| Variable | Por defecto | Web | Efecto |
|---|---|---|---|
| `RUSTMULE_NICK` | `rustmule` | Nick | Tu nombre en servidores y ante otros usuarios. Hasta 32 caracteres |
| `RUSTMULE_SHARE_FILES` | `true` | Compartir mis archivos | `true`: anuncia tus ficheros completos al servidor y a Kad, y se los sirve (cifrado) a quien los pida. `false`: no compartes nada. Antes se llamaba `RUSTMULE_ANNOUNCE_SHARED`, que sigue valiendo |
| `RUSTMULE_SHARED_DIRS` | — | Carpetas compartidas | Carpetas extra que compartir, además de la de descargas, separadas por comas y **con su ruta dentro del contenedor** (`/shared/musica,/shared/libros`). Tienen que estar montadas: ver [Carpetas](#carpetas-compartidas-extra). Hasta 20. No se aceptan carpetas del sistema ni las de configuración o temporales |
| `RUSTMULE_UPLOAD_LIMIT` | `50` | Límite de subida | Velocidad máxima de subida en KB/s, para todas las subidas juntas. `0` = sin límite. La web admite de 0 a 100000 |
| `RUSTMULE_UPLOAD_SLOTS` | `3` | Conexiones de subida | Cuántos usuarios pueden bajarse algo de ti a la vez; los demás esperan en cola. De 1 a 20 |
| `RUSTMULE_MAX_CONNECTIONS` | `40` | Conexiones máximas | Conexiones simultáneas con otros usuarios para descargar. Más conexiones, más fuentes a la vez, pero más carga para el router y la VPN. De 1 a 200 |
| `RUSTMULE_MAX_SESSIONS_PER_FILE` | `6` | Fuentes por descarga | Fuentes que descargan a la vez un mismo fichero. De 1 a 20 |

### Backend: carpetas

Son rutas **dentro del contenedor**. Normalmente no hace falta tocarlas:
cambia mejor qué carpeta de tu equipo se monta en ellas (ver
[Carpetas y datos](#carpetas-y-datos)).

| Variable | Por defecto | Efecto |
|---|---|---|
| `RUSTMULE_DATA_DIR` | `/data/config` | Configuración y estado: servidores, cola de descargas, histórico, ajustes, nodos de Kad… |
| `RUSTMULE_INCOMING_DIR` | `/data/downloads/incoming` | Descargas terminadas y verificadas. Siempre se comparte (si compartir está activado). Como la imagen la define, en Docker la **Carpeta de descargas** de Configuración sale con candado: cambia el volumen en vez de la ruta |
| `RUSTMULE_TEMP_DIR` | `/data/downloads/temp` | Descargas a medias. Ponla en el mismo volumen que `incoming`: así, al terminar, el fichero se mueve al instante en vez de copiarse |

### Backend: API y acceso a la web

| Variable | Por defecto | Efecto |
|---|---|---|
| `RUSTMULE_API_ADDR` | `0.0.0.0:8080` | Dirección y puerto donde escucha la API dentro del contenedor. Si la cambias, cambia también el puerto en `FIREWALL_INPUT_PORTS` de gluetun, en `ports` y en `RUSTMULE_BACKEND` del frontend |
| `RUSTMULE_API_TOKEN` | — | Contraseña de la API. Si la pones, toda petición tiene que llevarla y la web la pide una vez (pantalla «Contraseña de rustmule») y la recuerda en ese navegador. Recomendable si abres la web a otros dispositivos de casa |
| `RUSTMULE_CORS_ORIGIN` | — | Solo si sirves la web desde otra dirección distinta de la del backend (`https://mi-web.ejemplo`, o `*` para cualquiera). Con el frontend del compose no hace falta |

Haya contraseña o no, la API y la web **rechazan (403) a cualquiera que llegue
desde una IP pública**: solo responden a tu equipo, tu red de casa y Tailscale.

### Backend: registros

| Variable | Por defecto | Web | Efecto |
|---|---|---|---|
| `RUST_LOG` | `info` | — | Cuánto se escribe en el log del contenedor (`docker compose logs backend`): `error`, `warn`, `info`, `debug` o `trace`. Se puede afinar por módulo: `info,rustmule_core=debug`. No afecta a la auditoría |
| `RUSTMULE_AUDIT_LOG` | `false` | Auditoría | `true`: guarda lo que hace rustmule (conexiones, mensajes de servidor, errores, baneos) en `data/config/audit.log` y lo muestra en la página **Registro**. Rota a los 5 MB y guarda una copia, así que no pasa de unos 10 MB. Ojo: contiene IPs y nombres de ficheros |
| `RUSTMULE_AUDIT_VERBOSE` | `false` | Detalle de protocolo | `true`: añade a la auditoría los pasos internos de cada conexión. Para depurar |

### Variables que no sirven en Docker

Existen para otras formas de usar rustmule y en Docker no hacen falta:

| Variable | Para qué es |
|---|---|
| `RUSTMULE_DESKTOP` | Modo escritorio del zip de Windows (carpetas junto al programa, abrir el navegador). Es `false` en Linux |
| `RUSTMULE_NO_BROWSER` | En modo escritorio, no abrir el navegador al arrancar |
| `RUSTMULE_WEB_DIR` | Que el propio backend sirva la web, sin nginx. La imagen del backend no trae la web; en Docker la sirve el frontend |

### Frontend

| Variable | Por defecto | Efecto |
|---|---|---|
| `RUSTMULE_BACKEND` | `http://backend:8080` (imagen) · `http://gluetun:8080` con VPN | Dónde está la API, para que nginx le pase `/api`. Con VPN el backend no tiene red propia y se le alcanza a través de gluetun |

La imagen escucha en el puerto 8080, sin privilegios, y añade cabeceras de
seguridad (sin incrustar en otras webs y sin cargar nada de fuera).

### gluetun y Tailscale

El compose ya configura **gluetun** con estos valores; normalmente no hay que
tocarlos:

| Variable | Valor | Por qué |
|---|---|---|
| `VPN_SERVICE_PROVIDER` / `VPN_TYPE` | `protonvpn` / `wireguard` | Proveedor y protocolo |
| `PORT_FORWARD_ONLY` | `on` | Solo servidores de Proton con P2P y port forwarding |
| `VPN_PORT_FORWARDING` | `on` | Pedir el puerto reenviado (HighID) |
| `VPN_PORT_FORWARDING_UP_COMMAND` / `…_DOWN_COMMAND` | escribe y borra `/gluetun-state/forwarded_port` | Así le llega el puerto a rustmule (`RUSTMULE_PORT_FILE`) |
| `FIREWALL_INPUT_PORTS` | `8080` | Deja pasar por el cortafuegos de gluetun las peticiones del frontend a la API |
| `DOT` / `BLOCK_MALICIOUS` | `on` / `on` | DNS cifrado dentro del túnel (sin fugas al DNS de tu proveedor) y bloqueo de dominios maliciosos |

Para otras opciones (otro proveedor de VPN, elegir ciudad o servidor), mira la
[wiki de gluetun](https://github.com/qdm12/gluetun-wiki). Si cambias de
proveedor, comprueba que admite port forwarding y cómo pasa el puerto, o te
quedarás con LowID.

**Tailscale** (perfil `tailscale`) usa `TS_AUTHKEY` (de `.env`),
`TS_STATE_DIR=/var/lib/tailscale`, `TS_USERSPACE=true` (sin privilegios ni
dispositivo de red) y `TS_SERVE_CONFIG=/config/serve.json`, que publica la web
por HTTPS en tu red Tailscale (`tailscale/serve.json`).

## Carpetas y datos

Todo lo tuyo queda en la carpeta `data` junto al compose:

| En tu equipo | En el contenedor | Contenido |
|---|---|---|
| `data/downloads/incoming` | `/data/downloads/incoming` | Descargas terminadas |
| `data/downloads/temp` | `/data/downloads/temp` | Descargas a medias (`<HASH>.part` y su progreso) |
| `data/config` | `/data/config` | Configuración y estado (abajo) |

Ficheros de `data/config`:

| Fichero | Qué guarda |
|---|---|
| `settings.json` | Lo cambiado en la página Configuración |
| `servers.json` | Lista de servidores |
| `downloads.json` | Cola de descargas |
| `history.json` | Histórico de descargas |
| `known_files.json` | Hashes de tus ficheros compartidos, para no recalcularlos |
| `comments.json` | Tus valoraciones y comentarios |
| `nodes.dat` | Nodos de Kad que respondieron (no hace falta volver a importarlo) |
| `identity.json` | Tu identidad, si `RUSTMULE_ROTATE_USERHASH=false` |
| `audit.log` | La auditoría, si está activada |
| `ipfilter.dat` | Opcional, lo pones tú: IPs bloqueadas |

**Descargas en otro disco.** Cambia la parte izquierda del volumen en el
servicio `backend`, por ejemplo:

```yaml
    volumes:
      - /mnt/disco/rustmule:/data/downloads     # Linux
      # - D:/rustmule:/data/downloads           # Docker Desktop en Windows
      - ./data/config:/data/config
```

En Linux, esa carpeta tiene que ser del usuario 1000 (`sudo chown -R 1000:1000
/mnt/disco/rustmule`).

### Carpetas compartidas extra

Para compartir carpetas que ya tienes (música, libros…), móntalas **solo
lectura** en el backend y añádelas en **Configuración → Carpetas compartidas →
Elegir carpeta**, que muestra las carpetas del contenedor (o con
`RUSTMULE_SHARED_DIRS`):

```yaml
    volumes:
      - /home/yo/Musica:/shared/musica:ro
```

Con `:ro` rustmule no puede modificar ni borrar nada de esa carpeta, aunque se
lo pidas desde **Compartidos**.

## Acceso desde otros dispositivos

Por defecto la web solo se abre desde el propio equipo (`127.0.0.1`). Para
usarla desde el móvil u otro ordenador hay dos formas.

### En tu red de casa

1. Pon una contraseña en el backend: `RUSTMULE_API_TOKEN: ${RUSTMULE_API_TOKEN:?}`
   en su `environment:` y `RUSTMULE_API_TOKEN=una_contraseña_larga` en `.env`.
2. Publica la web en la red: en el servicio `frontend`, cambia
   `"127.0.0.1:3000:8080"` por `"3000:8080"`.
3. Aplica con `docker compose … up -d` y abre `http://<IP-del-equipo>:3000`
   desde el móvil. La web te pedirá la contraseña.

Es HTTP sin cifrar dentro de tu red. **No abras el puerto 3000 en el router**:
para entrar desde fuera, usa Tailscale. La app de Android, en el modo
«Conectar a mi ordenador», también sirve con esta dirección y contraseña.

### Con Tailscale, desde fuera de casa

Sin abrir ningún puerto y con HTTPS:

1. Crea una *auth key* en <https://login.tailscale.com/admin/settings/keys> y
   ponla en `.env` como `TS_AUTHKEY`.
2. Arranca también el perfil `tailscale`:
   ```bash
   docker compose -f docker-compose.yml -f docker-compose.images.yml --profile tailscale up -d
   # o compilando: docker compose --profile tailscale up -d --build
   ```
3. La web queda en `https://rustmule.<tu-tailnet>.ts.net`, solo para los
   dispositivos de tu red Tailscale.

## Actualizar, ver los logs, copias de seguridad y desinstalar

Usa siempre los mismos `-f` con los que arrancaste. Con imágenes publicadas y
VPN:

```bash
# Actualizar a la última versión (tus datos en ./data no se tocan)
git pull                                   # trae los compose nuevos, si los hay
docker compose -f docker-compose.yml -f docker-compose.images.yml up -d

# Compilando tú: git pull && docker compose up -d --build

# Ver los logs (Ctrl+C para salir)
docker compose logs -f backend
docker compose logs -f gluetun

# Parar y volver a arrancar
docker compose stop
docker compose start

# Quitar los contenedores (los datos se quedan)
docker compose down
```

**Copia de seguridad:** basta con guardar `data/config` (y `.env`). Las
descargas a medias están en `data/downloads/temp`.

**Desinstalar:**

```bash
docker compose down --rmi all --volumes    # contenedores, imágenes y volúmenes internos
rm -rf data                                # ¡borra descargas y configuración!
```

## Qué protege el contenedor

El backend corre con la configuración más restrictiva que le deja funcionar:

| Opción del compose | Qué consigue |
|---|---|
| `network_mode: "service:gluetun"` | Con VPN, el backend no tiene red propia: si la VPN cae, no tiene por dónde salir |
| `user: "1000:1000"` | No corre como root |
| `read_only: true` + `tmpfs: /tmp` | No puede modificar su propia imagen; solo escribe en `/data` y en un `/tmp` en memoria de 16 MB |
| `cap_drop: ALL` | Sin ningún privilegio especial del sistema |
| `no-new-privileges` | No puede ganar privilegios después de arrancar |
| `pids_limit: 256` | Limita los procesos, por si algo se descontrola |
| Puertos en `127.0.0.1` | La web y la API no se ven desde la red |

Además, rustmule solo escribe dentro de sus carpetas de descargas y
configuración, y nunca sirve ficheros a medias. Los detalles están en
[Seguridad](AVANZADO.md#seguridad).

## Windows con WSL2

Con Docker Desktop basta con lo de arriba. Si usas Docker Engine dentro de
WSL2, o tienes problemas:

- Trabaja en el sistema de ficheros de WSL, no en `/mnt/c` (más lento y sin
  permisos de Linux): `cp -r /mnt/c/Proyectos/rustmule ~/rustmule`.
- Comprueba el entorno, que también crea `.env` y la carpeta `data` con el
  dueño correcto:
  ```bash
  bash scripts/wsl2-check.sh            # con VPN
  bash scripts/wsl2-check.sh --novpn    # sin VPN
  ```
- La web se abre en <http://localhost:3000> desde el navegador de Windows. Las
  descargas están en `\\wsl$\<tu-distro>\home\<usuario>\rustmule\data\downloads\incoming`.
- **Con VPN no hay que abrir ningún puerto**, ni en el router ni hacia WSL2: todo
  entra por el túnel.
- **Sin VPN**, el puerto tiene que llegar desde el router hasta WSL2:
  - *Docker Desktop:* publica los puertos en Windows directamente; permite
    Docker en el Firewall de Windows cuando lo pregunte.
  - *Docker Engine en WSL, modo espejo* (Windows 11 22H2 o posterior): pon
    `networkingMode=mirrored` en la sección `[wsl2]` de
    `%USERPROFILE%\.wslconfig`, ejecuta `wsl --shutdown` y abre el puerto en
    PowerShell como administrador:
    `New-NetFirewallHyperVRule -Name rustmule-tcp -DisplayName "rustmule TCP" -Direction Inbound -VMCreatorId '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -Protocol TCP -LocalPorts 34423`
  - *Docker Engine en WSL, modo NAT:*
    `netsh interface portproxy add v4tov4 listenport=34423 listenaddress=0.0.0.0 connectport=34423 connectaddress=<IP de WSL, de hostname -I>`.
    La IP de WSL cambia al reiniciar, así que hay que repetirlo.

## NAS y gestores de contenedores

En Synology (Container Manager), Unraid, TrueNAS, Portainer y similares,
crea un **proyecto** o ***stack*** de Compose y pega el contenido de
`docker-compose.yml` (o de `docker-compose.novpn.yml`) con estos cambios:

- Pon las imágenes publicadas en vez de compilar: en `backend`,
  `image: ghcr.io/circuncidador/rustmule:latest` y quita `build: .`; en
  `frontend`, `image: ghcr.io/circuncidador/rustmule-web:latest` y quita
  `build: ./frontend`.
- Cambia `./data/...` por rutas absolutas del NAS (`/volume1/docker/rustmule/config`…),
  propiedad del usuario 1000 o con permiso de escritura para él.
- Las variables de `.env` se ponen en el apartado de variables de entorno del
  gestor.
- La VPN necesita `/dev/net/tun` y el permiso `NET_ADMIN` para gluetun. Si tu
  NAS no los tiene, usa el modo sin VPN.

## Problemas frecuentes

| Síntoma | Causa y solución |
|---|---|
| `Falta PROTONVPN_WIREGUARD_PRIVATE_KEY` / `set it in .env` | No hay `.env` o la clave está vacía. Ver el [paso 2](#paso-a-paso-con-vpn), o arranca sin VPN |
| El backend no arranca y gluetun está `unhealthy` | El backend espera a que la VPN funcione. Mira `docker compose logs gluetun`: clave mal copiada, o no hay servidores con port forwarding en esos países (prueba con otros en `PROTONVPN_COUNTRIES`) |
| gluetun falla con `/dev/net/tun` | Falta el módulo del túnel: `sudo modprobe tun` (Linux o Docker Engine en WSL) |
| La VPN conecta pero no baja nada | Pon `WIREGUARD_MTU=1280` en `.env` y aplica |
| LowID con VPN | La configuración WireGuard se creó sin **NAT-PMP (Port Forwarding)**, o la cuenta es gratuita. Comprueba que `docker compose exec backend cat /gluetun-state/forwarded_port` da un número |
| LowID sin VPN | El puerto 34423 TCP no está abierto en el router hacia tu equipo (o, en WSL2, no llega a WSL) |
| «the data folder is not writable» en el log; los ajustes no se guardan | La carpeta `data` es de root: `sudo chown -R 1000:1000 data` |
| La web carga pero no muestra nada o da error 502 | El backend no está en marcha: `docker compose ps` y `docker compose logs backend` |
| La web pide una contraseña | Pusiste `RUSTMULE_API_TOKEN`: escribe esa |
| Un ajuste sale con candado en Configuración | Lo fija una variable de entorno; quítala del compose para cambiarlo desde la web |
| Desde el móvil no abre | La web solo escucha en `127.0.0.1`: ver [Acceso desde otros dispositivos](#acceso-desde-otros-dispositivos) |
| `exec format error` | La imagen no es de tu arquitectura (por ejemplo, Raspberry Pi con sistema de 32 bits). Usa un sistema de 64 bits o compila con `--build` |

¿Algo que no está aquí? [Abre un issue](https://github.com/circuncidador/rustmule/issues)
con la salida de `docker compose ps` y de los logs (quita antes tu clave y tu
IP si aparecen).
