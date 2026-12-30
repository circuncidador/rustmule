# rustmule para usuarios avanzados

Todo lo técnico: Docker con VPN, cómo está hecho, seguridad, configuración,
API y desarrollo. Si solo quieres usar rustmule en Windows o en el móvil, el
[README](../README.md) lo explica paso a paso.

## Contenido

- [Arquitectura](#arquitectura)
- [Características](#características)
- [Seguridad](#seguridad)
- [Requisitos](#requisitos)
- [Arranque rápido con Docker (con VPN)](#arranque-rápido-con-docker-con-vpn)
- [Imágenes precompiladas](#imágenes-precompiladas)
- [Instalador de Windows (servicio)](#instalador-de-windows-servicio)
- [Windows sin Docker](#windows-sin-docker)
- [App para Android](#app-para-android)
- [Actualizar, parar y desinstalar](#actualizar-parar-y-desinstalar)
- [Desarrollo](#desarrollo)
- [Abrir los puertos con UPnP](#abrir-los-puertos-con-upnp)
- [Configuración](#configuración)
- [API](#api)
- [Estructura](#estructura)
- [Hoja de ruta](#hoja-de-ruta)
- [Contribuir](#contribuir)
- [Versiones](#versiones)

## Arquitectura

```
 navegador ──127.0.0.1:3000──▶ frontend (nginx sin privilegios)
                                   │ /api
                                   ▼
                     ┌───────────── gluetun ──────────────┐
                     │ VPN ProtonVPN + kill switch        │
                     │   backend (rustmuled, sin red      │──── túnel cifrado ───▶ Internet
                     │   propia: comparte la de gluetun)  │     servidores y clientes eD2k
                     └────────────────────────────────────┘     (siempre ofuscado)
```

## Características

- Conexión a servidores eD2k **siempre ofuscada** (Diffie-Hellman + RC4, como
  eMule). El puerto ofuscado se averigua por UDP o se lee del `server.met`.
- Búsquedas con filtros, divididas en palabras como eMule, en el servidor
  conectado, **globales** en el resto de la lista (por UDP, solo cifradas) y en
  la **red Kad**.
- **Kad** solo como cliente y solo con nodos que admiten cifrado: busca por
  palabras, encuentra fuentes para tus descargas sin depender de servidores y
  publica tus compartidos. Probado contra el Kad de aMule.
- **Subidas**: comparte tus ficheros completos solo con clientes que se
  conectan cifrados. Cola por orden de llegada, conexiones de subida y límite
  de velocidad configurables (por defecto 3 y 50 KB/s), y una página
  **Subidas** con quién se baja qué. Probado contra aMule 2.3.3: descarga
  completa de rustmule, idéntica byte a byte.
- Cola de descargas, importación de `server.met`, fuentes conectadas por
  descarga y velocidades totales en la barra de estado.
- **Histórico** de descargas terminadas, **«Limpiar completadas»** sin tocar
  los archivos y **selección múltiple** para pausar, cancelar, quitar, borrar o
  desbanear varias cosas de golpe en todas las listas.
- **Comentarios y valoraciones como eMule** (de «Falso o corrupto» a
  «Excelente», con 50 caracteres de texto): los tuyos se envían a quien se baja
  el fichero de ti, se publican en Kad y la valoración se anuncia al servidor;
  los de otros llegan de las fuentes y se buscan en Kad. Los resultados de
  búsqueda con información adicional (artista, álbum, duración, códec,
  valoración del servidor) muestran un icono para leerla.
- **Descargas** desde otros clientes con conexiones **ofuscadas obligatorias**.
  Cada parte de 9,28 MB se verifica con MD4 contra el *hashset* del fichero
  (que a su vez se comprueba contra el hash del enlace). Retoma tras un
  reinicio.
- Probado contra **aMule 2.3.3 real** con obfuscación obligatoria en ambos
  lados: descarga completa y verificada byte a byte.
- Probado en la red eD2k real: conexión ofuscada con HighID, fuentes y
  descargas.
- Panel de seguridad, VPN con *kill switch* (gluetun + ProtonVPN) y Tailscale
  preparado.
- Registro de auditoría opcional con ventana en vivo, página de
  Configuración, borrado seguro de compartidos desde la web.
- **Web adaptada al móvil** (menú desplegable y tablas compactas) y **app
  para Android** con rustmule completo dentro, o como mando de un rustmule en
  un ordenador.
- **Zip para Windows** que se usa con doble clic, sin Docker, y acceso desde
  el móvil con contraseña.
- Lista de servidores y nodos de Kad descargables con un botón.

**Todavía no** (ver [Hoja de ruta](#hoja-de-ruta)):

- Compartir descargas a medias (solo se comparten ficheros completos, a
  propósito), fuentes Kad que necesitan intermediario (*buddy*), ficheros
  comprimidos en tránsito, créditos con identificación segura.
- Login en la interfaz web: la web y la API solo escuchan en `127.0.0.1`.

## Seguridad

### Lo que protege rustmule y lo que no

En eD2k, **el servidor ve tus búsquedas y qué ficheros pides**, y **cualquiera
que pida fuentes de un fichero ve la IP de quien lo tiene**. Ningún cliente
puede evitarlo: es como funciona la red. Por eso hay dos capas:

| Capa | Frente a quién protege |
|---|---|
| **VPN** (gluetun + ProtonVPN, con *kill switch*) | Servidores y otros clientes ven la IP de la VPN, nunca la tuya. Si el túnel cae, rustmule se queda sin red. |
| **Ofuscación obligatoria** | Tu proveedor (o quien mire la línea) ve bytes aleatorios, no eD2k. |

Además rustmule reduce lo que se puede saber de ti:

- **User hash nuevo en cada arranque**: nadie puede enlazar tus sesiones aunque
  la IP de la VPN cambie (`RUSTMULE_ROTATE_USERHASH`).
- **Solo sirve ficheros completos y solo por conexiones cifradas**: un cliente
  que llega sin cifrar recibe «no tengo ese fichero», sea cual sea la política
  de ofuscación. Nunca comparte descargas a medias, así que nadie sabe qué
  estás bajando, y rechaza las peticiones de ver tu lista de compartidos: cada
  fichero solo se confirma a quien lo pide por su hash.
- **Subidas acotadas**: un hueco y pocas plazas de cola por IP, cola máxima de
  500, y los ficheros se abren desde su carpeta compartida sin poder salir de
  ella; si cambian desde que se calculó su hash, no se sirven.
- **No revela qué partes tienes**: no usa las peticiones extendidas de eMule.

### Confinamiento en disco

- Todo acceso a disco pasa por manejadores de directorio *capability-based*
  (`cap-std`) abiertos una vez sobre `temp` e `incoming`. El sistema operativo
  rechaza `..`, rutas absolutas y enlaces simbólicos que salgan de ellos.
- Los ficheros a medias se llaman `<HASH>.part`. El nombre que viene de la red
  no se usa nunca como ruta.
- El nombre final se sanea: sin separadores, sin `..`, sin caracteres de
  control ni trucos Unicode de dirección, sin nombres reservados de Windows,
  máximo 200 bytes. Si choca, se añade `(1)`, `(2)`…
- Los ficheros se crean con permisos `0600` y nunca ejecutables.
- El contenedor del backend corre como uid 1000, con el sistema de ficheros en
  solo lectura, sin capacidades y con `no-new-privileges`. Solo puede escribir
  en `/data` y en un `/tmp` de 16 MB.

### Control de conexiones

- **Solo direcciones públicas**: se rechazan loopback, redes privadas,
  link-local, CGNAT (incluido el rango de Tailscale), multicast y reservadas.
  Un servidor malicioso no puede hacer que rustmule conecte a tu red local ni a
  otros contenedores.
- Sin puertos por debajo de 1024 para clientes.
- Compatible con `ipfilter.dat` de eMule (ponlo en `data/config/`).
- Como mucho 3 conexiones entrantes por IP, 64 *handshakes* simultáneos y 40
  conexiones salientes. Hay tiempos límite en cada fase.
- Un cliente solo puede escribir en los bloques que le pedimos a *esa* sesión,
  sin solapes. Las partes verificadas quedan congeladas.
- Una parte que no pasa el MD4 se borra y se vuelve a pedir. Si la mandó un
  único cliente, queda **baneado 24 h**. Si la mandaron varios, cada uno recibe
  un aviso, y con 3 avisos en una hora el baneo es de 6 h. Lo mismo para quien
  rompa el protocolo.
- Paquetes de 256 KiB como máximo y lectura de red con comprobación de límites
  en todos los campos.

## Requisitos

- **Docker** con Compose v2: Docker Desktop (Windows/macOS) o Docker Engine
  (Linux, o dentro de WSL2).
- **Git**, para clonar el repositorio.
- Para el modo con VPN (recomendado): una cuenta de **ProtonVPN de pago**, que
  es la que permite *port forwarding* y, con él, HighID.
- Para el modo sin VPN: poder redirigir un puerto TCP del router a tu equipo.
  Tu IP real será visible.
- Unos 2 GB libres para compilar las imágenes la primera vez, más el espacio
  de tus descargas.

Clona el proyecto:

```bash
git clone https://github.com/circuncidador/rustmule.git
cd rustmule
```

## Arranque rápido con Docker (con VPN)

Necesitas una cuenta de pago de ProtonVPN, que es lo que permite *port
forwarding* y por tanto HighID.

1. En ProtonVPN → *Downloads* → *WireGuard configuration*, crea una
   configuración para un servidor P2P con **NAT-PMP (Port Forwarding)**
   activado y copia el valor de `PrivateKey`.
2. Copia la plantilla `.env` y pon la clave:
   ```bash
   cp .env.example .env
   # edita .env: PROTONVPN_WIREGUARD_PRIVATE_KEY=...
   ```
3. Arranca:
   ```bash
   docker compose up -d --build
   ```
4. Abre <http://localhost:3000>, importa un `server.met` actualizado en
   **Servidores** y pulsa **Conectar**. El escudo verde de la cabecera indica
   que el túnel está activo y la ofuscación es obligatoria.

No hace falta abrir puertos en el router: entra todo por el puerto que asigna
ProtonVPN, que rustmule sigue automáticamente aunque cambie.

Sin VPN (tu IP será visible): `docker compose -f docker-compose.novpn.yml up -d --build`.
En ese caso redirige en el router el puerto **34423/TCP** (y 42336/UDP para
cuando llegue Kad) hacia tu PC.

### En Windows con WSL2

Con la VPN **no hace falta abrir ningún puerto**, ni en el router ni hacia
WSL2. Gluetun abre el túnel de dentro hacia fuera y los demás clientes entran
por el puerto que ProtonVPN redirige *dentro de ese túnel*, así que la red NAT
de WSL2 no interviene. Los puertos que tengas abiertos en el router hacia tu PC
solo sirven para `docker-compose.novpn.yml`; con la VPN puedes cerrarlos.

1. Instala Docker: Docker Desktop con la integración WSL activada para tu
   distro, o Docker Engine dentro de WSL.
2. Trabaja dentro del sistema de ficheros de WSL, no en `/mnt/c`, que es más
   lento y donde no se aplican los permisos:
   ```bash
   cp -r /mnt/c/Proyectos/rustmule ~/rustmule && cd ~/rustmule
   ```
3. Comprueba el entorno (crea `.env` y las carpetas de datos con el dueño
   correcto):
   ```bash
   bash scripts/wsl2-check.sh
   ```
4. Pon tu clave de ProtonVPN en `.env` y arranca: `docker compose up -d --build`.
5. Abre <http://localhost:3000> en el navegador de Windows. WSL2 reenvía
   `localhost` a Windows.

Las descargas quedan en `\\wsl$\<tu-distro>\home\<usuario>\rustmule\data\downloads\incoming`,
que se abre desde el Explorador.

**Cómo comprobar que funciona:**

```bash
docker compose logs gluetun | grep -iE "port forward|public ip"   # puerto e IP de la VPN
docker compose exec backend cat /gluetun-state/forwarded_port      # el puerto que usa rustmule
```

En la web, el escudo de la cabecera debe estar verde y **Seguridad** debe
mostrar `tun0 activo` y el puerto asignado. Para probar el *kill switch*:
`docker compose stop gluetun` y rustmule se queda sin red.

**Si algo falla:**

- La VPN conecta pero no pasa tráfico: pon `WIREGUARD_MTU=1280` en `.env`.
- gluetun no arranca por `/dev/net/tun`: con Docker Engine en WSL, `sudo modprobe tun`.
- LowID con la VPN: revisa que la configuración WireGuard de Proton se generó
  con **NAT-PMP (Port Forwarding)** y que los logs de gluetun muestran un puerto.

### Sin VPN en WSL2

Tu IP real será visible. El router tiene que redirigir **34423/TCP** a tu PC, y
desde ahí tiene que llegar al contenedor. Cómo se consigue depende de tu Docker
(`docker info --format '{{.OperatingSystem}}'`):

- **Docker Desktop:** publica el puerto directamente en Windows. Basta con la
  redirección del router y con permitir Docker en el firewall de Windows cuando
  lo pregunte.
- **Docker Engine dentro de WSL**, con una de estas dos opciones:
  - *Modo de red espejo* (Windows 11 22H2 o posterior): pon `networkingMode=mirrored`
    en la sección `[wsl2]` de `%USERPROFILE%\.wslconfig`, ejecuta `wsl --shutdown` y
    abre el puerto en el firewall de Hyper-V (PowerShell como administrador):
    `New-NetFirewallHyperVRule -Name rustmule-tcp -DisplayName "rustmule TCP" -Direction Inbound -VMCreatorId '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}' -Protocol TCP -LocalPorts 34423`
  - *portproxy* (modo NAT): `netsh interface portproxy add v4tov4 listenport=34423 listenaddress=0.0.0.0 connectport=34423 connectaddress=<IP de wsl hostname -I>`.
    La IP de WSL cambia al reiniciar, así que habrá que repetirlo.

```bash
bash scripts/wsl2-check.sh --novpn
docker compose -f docker-compose.novpn.yml up -d --build
```

### Acceso desde otros dispositivos con Tailscale (opcional)

Está preparado pero apagado. Para activarlo:

1. Crea una *auth key* en <https://login.tailscale.com/admin/settings/keys> y
   ponla en `.env` como `TS_AUTHKEY`.
2. `docker compose --profile tailscale up -d`
3. La web queda en `https://rustmule.<tu-tailnet>.ts.net`, solo dentro de tu
   red Tailscale y sin abrir ningún puerto.

### Datos

| Carpeta | Contenido |
|---|---|
| `data/config` | servidores, cola de descargas, `ipfilter.dat` opcional |
| `data/downloads/incoming` | descargas terminadas y verificadas |
| `data/downloads/temp` | descargas a medias (`<HASH>.part` + progreso) |

> En Linux, si `./data` lo crea Docker como root, el contenedor (uid 1000) no
> podrá escribir: `mkdir -p data/config data/downloads && sudo chown -R 1000:1000 data`.

## Imágenes precompiladas

Cada versión publica dos imágenes en GitHub Packages, para **amd64** (PC,
servidores) y **arm64** (Raspberry Pi 4/5 con sistema de 64 bits, Mac con Apple
Silicon, servidores ARM):

| Imagen | Contenido |
|---|---|
| `ghcr.io/circuncidador/rustmule` | backend (`rustmuled`) |
| `ghcr.io/circuncidador/rustmule-web` | interfaz web (nginx) |

Etiquetas: la versión exacta (`0.2.0`), la serie (`0.2`, recibe las
correcciones) y `latest`. Docker elige solo la arquitectura de tu equipo.

Para usarlas en vez de compilar, añade `docker-compose.images.yml`:

```bash
docker compose -f docker-compose.yml -f docker-compose.images.yml up -d
# o sin VPN:
docker compose -f docker-compose.novpn.yml -f docker-compose.images.yml up -d
```

Para fijar una versión, pon `RUSTMULE_VERSION=0.2.0` en `.env`. Para
actualizar, repite el mismo comando: descarga la imagen nueva si la hay.

## Instalador de Windows (servicio)

Cada versión publica también `rustmule-X.Y.Z-windows-instalador.exe`, hecho
con [Inno Setup](https://jrsoftware.org/isinfo.php) desde
`windows/installer/rustmule.iss`. Instala rustmule en `C:\Program Files\rustmule`
como **servicio de Windows**:

- Arranca con el equipo, aunque nadie haya iniciado sesión, con la cuenta
  restringida **Servicio local** (sin permisos de administrador; solo puede
  escribir en sus carpetas). Si falla, Windows lo vuelve a arrancar (a los
  10 s, al minuto y cada 5 minutos).
- Datos, ajustes y registro en `C:\ProgramData\rustmule`. Los ajustes salen
  de dos ficheros con las mismas variables `RUSTMULE_*` de siempre:
  `instalador.env`, que el instalador reescribe en cada instalación (por
  ahora, la carpeta de descargas), y **`rustmule.env`**, el tuyo, que manda y
  que el instalador nunca toca. Por ejemplo, para usarlo desde el móvil:
  `RUSTMULE_API_ADDR=0.0.0.0:18080` y `RUSTMULE_API_TOKEN=tu contraseña`, y
  `net stop rustmule` + `net start rustmule`. El registro está en
  `rustmule.log` (empieza de nuevo pasados 5 MB).
- La carpeta de descargas se elige en el asistente (por defecto
  `C:\Users\Public\Downloads\rustmule`) y se recuerda en la siguiente
  instalación. Sin asistente: `/VERYSILENT /DESCARGAS="D:\Descargas"`.
- **Actualizar** es instalar encima: el instalador para el servicio, cambia
  los ficheros, ejecuta `rustmule.exe service install` (que crea el servicio
  o actualiza el que hay) y lo vuelve a arrancar.
- Añade una regla del Firewall para `rustmule.exe` (un servicio no puede
  mostrar el aviso), un acceso «rustmule» en el menú Inicio que abre
  `http://127.0.0.1:18080` y, si se marca, se queda los enlaces `ed2k://`.
- **Abrir descargas**: un servicio no puede abrir nada en tu escritorio. La
  web pide un **vale** (`POST /api/files/{hash}/ticket`), aleatorio, de un
  solo uso y que caduca al minuto, y abre `rustmule-abrir:<vale>`. Windows
  se lo pasa a **`rustmule-abrir.exe`**, que corre en tu sesión sin ventana,
  lo canjea (`GET /api/open-ticket/{vale}`, solo desde el propio equipo) y
  abre el fichero, su carpeta o la de descargas. Una web ajena puede abrir
  esa dirección, pero no conseguir un vale. Los enlaces `ed2k://` también
  pasan por él, sin ventana negra.
- Desinstalar quita el servicio, la regla y los protocolos; los datos y las
  descargas se quedan.

A mano: `rustmule.exe service install`, `service uninstall`, y
`service run --foreground` para ver en la consola qué le pasa al servicio.

El CI compila el instalador y lo prueba en `windows-latest`: instala sin
asistente, comprueba que el servicio arranca (automático, Servicio local),
responde y usa la carpeta elegida, que los vales y el protocolo funcionan y
que está la regla del Firewall; instala otra vez encima; desinstala y
comprueba que no queda nada salvo los datos.

## Windows sin Docker

Cada versión publica `rustmule-X.Y.Z-windows.zip` en la página de la release,
para quien no quiere Docker ni WSL. Dentro, en la carpeta `rustmule`:

| Archivo | Qué es |
|---|---|
| `rustmule.exe` | El mismo `rustmuled` de Docker, compilado para Windows (x86_64) |
| `web\` | La web, que en este modo sirve el propio `rustmule.exe` (sin nginx) |
| `rustmule para el movil.bat` | Pide una contraseña y abre rustmule a la wifi de casa |
| `LEEME.txt` | Los pasos para quien no ha leído esto |

Al arrancar en Windows, rustmule usa el **modo escritorio** (en Linux o macOS
se activa con `RUSTMULE_DESKTOP=1`):

- Datos en `datos\`, descargas terminadas en `Descargas\`, ambos junto al
  `.exe`. Si mueves la carpeta entera, se lleva todo.
- La web y la API escuchan en `http://127.0.0.1:18080`, solo en ese ordenador,
  y se abre el navegador (`RUSTMULE_NO_BROWSER=1` para que no).
- La consola solo muestra avisos y errores, para que se lea el texto de
  bienvenida. El registro completo está en la página **Registro**.
- **Sin VPN**: como en el móvil, tu IP real es la que ven servidores y
  clientes, aunque la ofuscación sigue siendo obligatoria. Si quieres
  ocultarla, usa la app de tu VPN para Windows (por ejemplo, la de ProtonVPN)
  y abre el puerto en el router si quieres HighID.
- Cualquier variable de entorno sigue mandando sobre estos valores.

### Acceso desde el móvil o desde otro ordenador

`rustmule para el movil.bat` define `RUSTMULE_API_TOKEN` con la contraseña que
escribas y `RUSTMULE_API_ADDR=0.0.0.0:18080`, y muestra la dirección del
ordenador en la red de casa. En modo escritorio rustmule **se niega a
escuchar fuera de `127.0.0.1` sin contraseña**.

- La web pide la contraseña una vez (pantalla «Contraseña de rustmule») y la
  guarda en ese navegador. Viaja codificada en la cabecera
  `Authorization: Bearer …` o en `?token=` (WebSocket, descarga del registro).
- Los archivos de la web se sirven sin contraseña, porque la página tiene que
  cargar para pedirla, pero, como la API, solo a direcciones locales o
  privadas (LAN, Tailscale). Desde una IP pública: 403.
- Es HTTP sin cifrar dentro de tu red. Para salir de casa, usa
  [Tailscale](#acceso-desde-otros-dispositivos-con-tailscale-opcional) en vez
  de abrir el puerto 18080 en el router.

Lo mismo sirve con Docker: define `RUSTMULE_API_TOKEN` en el backend y publica
el puerto del frontal en la red de casa (`"3000:8080"` en vez de
`"127.0.0.1:3000:8080"`).

### Enlaces ed2k desde el navegador

**Configuración → Enlaces ed2k** registra `rustmule.exe` como programa de
`ed2k://` en `HKCU\Software\Classes\ed2k` (solo para ese usuario, sin
administrador; `POST /api/link-handler`). Windows lo arranca con el enlace:

- Si ya hay un rustmule escuchando en `127.0.0.1:18080`, abre su web con
  `?ed2k=<enlace>` y termina: la web, que conoce la contraseña, añade la
  descarga.
- Si no, arranca como siempre y abre la web con el enlace.

Si el `.exe` cambia de carpeta, al arrancar se actualiza el registro.
Desactivarlo solo borra la clave si apunta a rustmule. Si eMule estaba
registrado para el mismo usuario, esa entrada se sustituye; si lo estaba para
todo el equipo, vuelve a mandar al desactivarlo. Los separadores codificados
(`ed2k://%7Cfile%7C…`) se aceptan.

### Compilación para Windows

`.github/workflows/windows.yml` lo compila en `windows-latest` (con NASM para
aws-lc), empaqueta el zip y comprueba que `rustmule.exe` arranca y sirve la
página antes de publicarlo. Corre en cada *pull request* que toca el código, a
mano desde **Actions → Windows → Run workflow** (el zip queda como artefacto)
y en cada release.

## App para Android

Cada versión publica también una APK (`rustmule-X.Y.Z-arm64.apk`) en la página
de la release. Es **rustmule entero en el móvil**: el mismo `rustmuled` que la
imagen de Docker, compilado para Android, y la misma web dentro de la app. No
necesita el Docker ni otro ordenador.

- Para móviles ARM de 64 bits (arm64-v8a), Android 8 o superior: casi todos
  los de los últimos años.
- Instálala desde el navegador del móvil: Android pedirá permitir apps de
  origen desconocido para ese navegador.
- **Sin VPN**: en el móvil no hay gluetun ni *kill switch*. La ofuscación sigue
  siendo obligatoria, pero tu IP real es la que ven servidores y clientes.
  Normalmente tendrás **LowID**: descargas de quien tiene HighID y por Kad, y
  subes menos.
- Sigue funcionando con la pantalla apagada mientras haya una notificación
  fija; **Salir** en esa notificación lo para. Gasta batería y datos: mejor con
  wifi y cargador.
- **Carpeta de descargas**: por defecto `Download/rustmule`, donde la ven el
  gestor de archivos, la galería y los reproductores. `rustmuled` escribe con
  rutas normales (y se confina con cap-std), así que Android exige
  **«Acceso a todos los archivos»** (`MANAGE_EXTERNAL_STORAGE`, Android 11+) o
  el permiso de almacenamiento (8–10). La app lo pide solo si eliges una
  carpeta así; sin él, usa la privada
  (`Android/data/io.github.circuncidador.rustmule/files/incoming`). Se puede
  elegir otra, de la memoria o de la tarjeta SD, con el selector del sistema
  (**Ajustes de rustmule** o **Configuración → Carpeta de descargas**); al
  cambiarla, el servicio reinicia `rustmuled`. Lo ya descargado se queda
  donde estaba. Los temporales siempre van en el almacenamiento de la app, y
  al terminar se copian si la carpeta está en otro disco.
- **Abrir lo descargado**: doble toque en Transferencias o Histórico. La web
  local se lo pide a la app por el puente y la app lo abre con la que toque
  mediante un `FileProvider` (solo esa app recibe permiso para ese fichero).
  Las APK no se instalan desde aquí.
- La configuración, en el almacenamiento privado de la app.
- **Si la app se cierra**, `RustmuleApp` guarda el error (versión, modelo,
  versión de Android y la traza) en `files/last-crash.txt` y, al abrirla de
  nuevo, `CrashActivity` lo muestra con botones para copiarlo o compartirlo
  antes de arrancar nada. Si cae el motor del WebView, se recarga la página
  en vez de cerrarse la app. El registro de `rustmuled` está en
  `files/rustmuled.log`.
- Dependencias mínimas: `androidx.webkit` y el `androidx.core` 1.1.0 que trae
  (para `FileProvider`). Las versiones nuevas de `androidx.core` añaden
  `androidx.startup` y `profileinstaller`, que se ejecutan en cada arranque.
- La API solo escucha en el propio móvil y pide un token nuevo en cada
  arranque, para que ninguna otra app instalada pueda manejar rustmule.

La app se ofrece para los enlaces `ed2k:` (filtro `VIEW`/`BROWSABLE`): al
tocar uno en el navegador, abre la web con `?ed2k=<enlace>` y la web lo añade,
tanto en modo móvil como en modo mando.

### Usarla como mando de un rustmule en un ordenador

Al abrirla por primera vez pregunta **¿Dónde está tu rustmule?**:

- **Usar en este móvil**: lo descrito arriba.
- **Conectar a mi ordenador**: escribe la dirección de un rustmule de tu red
  (`http://192.168.1.20:18080` con el zip de Windows abierto con
  `rustmule para el movil`, o la del frontal de Docker). La app no arranca
  nada en el teléfono y abre la web de ese rustmule como lo haría un
  navegador; la contraseña la pide la propia web. A esa página **no** se le
  da el puente JavaScript de la app, que lleva el token local.

Se cambia manteniendo pulsado el icono de rustmule → **Ajustes de rustmule**,
o desde el aviso que sale si el ordenador no responde. Como esa dirección la
escribe el usuario, la app permite HTTP sin cifrar (`network_security_config`).

En este modo, abrir un fichero lo **descarga al móvil**: la app se identifica
(`rustmule-app` en el agente de usuario), la web pide el fichero como
descarga y la app se lo pasa al gestor de descargas de Android, que lo guarda
en `Download/rustmule` y la app lo abre al terminar.

### Después de instalarla

No hay que configurar nada técnico (ni VPN, ni puertos, ni variables): la app
pone las carpetas, el puerto de la API y el token. Solo:

1. **Permite la instalación** desde el navegador con el que bajaste la APK
   (Android lo pide la primera vez).
2. **Permite las notificaciones** al abrirla (Android 13 o superior): esa
   notificación es la que mantiene rustmule vivo en segundo plano y la que
   tiene el botón **Salir**.
3. **Quita la optimización de batería**: *Ajustes → Aplicaciones → rustmule →
   Batería → Sin restricciones*. Sin esto, algunos fabricantes (Xiaomi,
   Samsung, Huawei, OnePlus…) cortan las descargas al apagar la pantalla.
4. Dentro de rustmule, lo mismo que en Docker: importa un `server.met` o
   añade un servidor en **Servidores**, pulsa **Descargar e importar** en
   **Kad** (la URL ya viene puesta), conéctate y, si quieres, activa
   **Conectar al arrancar** en Configuración. Revisa también el **límite de
   subida** si te preocupan los datos.

No hay opción de «solo wifi»: con datos móviles consume lo que descargue y
suba. Si dejas la carpeta privada, desde Android 11 muchos gestores de
archivos no muestran `Android/data`; por USB se ve siempre.

### Compilación

También se compila en cada PR que toca el código (artefacto `rustmule-apk` en
la pestaña Actions) y a mano desde *Actions → Android → Run workflow*.

**Firma.** Sin secretos, la APK se firma con una clave de depuración distinta
en cada compilación, y Android no deja instalarla encima de la anterior: hay
que desinstalar primero. Para que las actualizaciones se instalen sin perder
datos, crea una vez tu clave en tu ordenador:

```bash
keytool -genkeypair -v -keystore rustmule.jks -alias rustmule \
  -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 rustmule.jks > rustmule.jks.b64
```

y añade en *Settings → Secrets and variables → Actions* los secretos
`ANDROID_KEYSTORE_BASE64` (el contenido de `rustmule.jks.b64`),
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` (`rustmule`) y
`ANDROID_KEY_PASSWORD`. Guarda `rustmule.jks` en un sitio seguro y no lo subas
al repositorio.

## Actualizar, parar y desinstalar

```bash
# Actualizar a la última versión (tus datos en ./data no se tocan)
git pull
docker compose up -d --build            # o -f docker-compose.novpn.yml

# Ver los logs
docker compose logs -f backend

# Parar
docker compose down

# Desinstalar: para, borra las imágenes y, si quieres, tus datos
docker compose down --rmi local
rm -rf data                              # ¡borra descargas y configuración!
```

## Desarrollo

Necesitas Rust estable (≥ 1.88) y Node 22.

```bash
# Backend (API en :8080)
RUSTMULE_DATA_DIR=./data/config RUSTMULE_INCOMING_DIR=./data/incoming \
RUSTMULE_TEMP_DIR=./data/temp cargo run -p rustmuled

# Frontend (Vite en :5173, hace proxy de /api a :8080)
cd frontend && npm install && npm run dev
```

En PowerShell, las variables se ponen así:
`$env:RUSTMULE_DATA_DIR="./data/config"; cargo run -p rustmuled`.

Para probar sin tocar la red real hay un servidor eD2k falso, con
ofuscación como los servidores actuales:

```bash
python3 scripts/fake_server.py            # 127.0.0.1:4661
RUSTMULE_SERVERS=127.0.0.1:4661 RUSTMULE_ALLOW_PRIVATE_PEERS=true cargo run -p rustmuled
```

Para probar descargas reales contra aMule, configúralo con ofuscación
obligatoria, comparte un fichero y apunta el servidor falso a él:

```bash
cargo run -p rustmuled -- hash fichero.bin        # imprime su enlace ed2k
python3 scripts/fake_server.py --source 127.0.0.1:4662:<USERHASH_DE_AMULE> --file "<enlace>"
```

Calidad:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # incluye un test de extremo a extremo con servidor falso
cd frontend && npx oxlint src && npm run build
```

## Abrir los puertos con UPnP

**Configuración → Abrir los puertos con UPnP** (o `RUSTMULE_UPNP=true`), como
la opción de eMule. Desactivada por defecto.

- Busca el router con SSDP y le pide reenviar a este equipo el **puerto TCP
  de clientes** y, con Kad, el **UDP de Kad**, cada uno al mismo puerto. Nunca
  el de la web ni el de la API.
- Las aperturas llevan una concesión de una hora que se renueva cada media
  hora; si cambia el puerto TCP se cierra el viejo y se abre el nuevo; al
  desactivar la opción o salir se quitan. Si rustmule muere sin cerrarlas,
  el router las retira al acabar la concesión. Si el router solo acepta
  aperturas permanentes, se usan y se quitan igualmente al salir.
- Si el router rechaza una, no queda nada a medias, y el motivo se muestra
  en Configuración y en **Seguridad → UPnP** (puerto usado por otro equipo,
  UPnP desactivado en el router…). Sin router con UPnP, reintenta cada 10
  minutos.
- `igd-next` solo acepta direcciones de control del mismo equipo que
  contestó a la búsqueda, así que otro aparato de la red no puede desviarlo.
- **Con VPN** (`RUSTMULE_REQUIRE_INTERFACE` o `RUSTMULE_PORT_FILE`) queda
  bloqueada: el puerto lo abre la VPN, y UPnP abriría el router de casa fuera
  del túnel y del kill switch.
- **En Docker sin VPN** solo funciona con `network_mode: host`: en la red
  puente del contenedor la búsqueda (multidifusión) no llega al router. En el
  zip de Windows y en la app de Android funciona directamente.

## Configuración

La página **Configuración** de la web cubre lo habitual: nick, conectar al
arrancar, puerto, límites de conexiones, ofuscación, identidad, anunciar
compartidos y carpetas compartidas. Se guarda en `data/config/settings.json`.

Cada variable `RUSTMULE_*` que pongas en `docker-compose.yml` **gana y bloquea**
ese ajuste en la web (sale con un candado). Así la política de seguridad del
compose (ofuscación obligatoria, túnel VPN, puerto de la VPN) no se puede
rebajar desde el navegador. Para gestionar un ajuste desde la web, quita su
variable del compose.

Las carpetas compartidas extra tienen que estar montadas en el contenedor. No
se aceptan carpetas del sistema ni ninguna que contenga la configuración o los
temporales.

### Red Kad

Kad es la red sin servidores de eMule. Para entrar hace falta una lista
inicial de nodos: en la página **Kad**, sube un `nodes.dat` o pega su URL (la
descarga la hace rustmule, por la VPN si la usas, y solo acepta direcciones
públicas). Después rustmule guarda los nodos que responden en
`data/config/nodes.dat` y ya no hace falta volver a importarlo.

Con Kad conectado, las búsquedas también preguntan a Kad (interruptor **Kad**
en Buscar) y cada descarga busca fuentes en Kad al empezar y cada 20 minutos.

Cómo protege tu privacidad:

- **Solo como cliente.** rustmule no se presenta a la red (nunca envía *hello*),
  así que nadie lo añade como nodo, le hace llegar búsquedas ajenas ni guarda
  nada en él. Pregunta y, si compartes, publica.
- **Publica solo si te pueden alcanzar.** Con «Compartir» activado y HighID en
  el servidor (o un puerto reenviado por la VPN), guarda en los nodos más
  cercanos que tienes cada fichero completo y bajo qué palabras encontrarlo,
  como eMule: fuentes cada 5 h y palabras cada 24 h, siempre cifrado y con
  «cifrado obligatorio» en tus datos de fuente.
- **Solo cifrado.** Habla únicamente con nodos que admiten el cifrado de Kad
  (versión 6 o superior) y todo lo que envía va cifrado. Lo que llega sin
  cifrar se descarta.
- **Solo respuestas a lo que ha preguntado.** Cada respuesta tiene que
  devolver la clave de verificación que rustmule le dio a ese nodo y coincidir
  con una petición pendiente; lo demás se ignora.
- **Identidad nueva en cada arranque**, y las fuentes pasan los mismos filtros
  que las de los servidores (cifrado obligatorio, lista de IPs, baneos).

Kad usa el puerto UDP de rustmule (`RUSTMULE_UDP_PORT`). Como no recibe
peticiones de otros nodos, funciona aunque ese puerto no esté abierto en el
router.

### Comentarios y valoraciones

Como en eMule, cada fichero que tienes (descargando, compartido o en el
histórico) se puede valorar: **Falso o corrupto, Malo, Normal, Bueno o
Excelente**, con un comentario de hasta 50 caracteres. Sirve sobre todo para
avisar de los *fakes*.

- Tu valoración se envía a quien se baja ese fichero de ti, se publica en Kad
  (cada 24 h, cifrado, aunque no tengas HighID) y la puntuación va al servidor
  con el resto de tus compartidos.
- Las de otros llegan solas de las fuentes de las que descargas y se buscan en
  Kad al empezar cada descarga o con **Buscar en Kad** en la ventana de
  comentarios. Se guardan solo en memoria y se tratan como texto no fiable.
- En **Buscar**, el icono de papel con texto abre la información adicional del
  resultado (artista, álbum, duración, bitrate, códec, formato y valoración del
  servidor) y sus comentarios.

### Subidas

Todo lo que hay en `incoming` y en las carpetas compartidas se anuncia al
servidor y en Kad, y se sirve a quien lo pida por una conexión cifrada. Se
puede apagar con **Compartir mis archivos** en Configuración.

- **Conexiones de subida** (por defecto 3): cuántos clientes se bajan algo de
  ti a la vez. Los demás esperan en la cola por orden de llegada; cuando se
  libera un hueco, rustmule llama al primero (si tiene HighID) o se lo da
  cuando vuelve a preguntar.
- **Límite de subida** (por defecto 50 KB/s, 0 = sin límite): para todas las
  subidas juntas, con un envío constante como el de eMule.
- Cada cliente sube como mucho una parte (unos 9,5 MB) o media hora seguida si
  hay alguien esperando; después vuelve a la cola.

La página **Subidas** muestra quién se está bajando qué y la cola. En
**Compartidos** se ve cuánto se ha subido de cada fichero desde el arranque.
Para que te puedan llamar y descargar, necesitas HighID: el puerto TCP abierto
en el router o reenviado por la VPN.

### Búsqueda global

Como en eMule, cada búsqueda va al servidor al que estás conectado y, con el
interruptor **Global** (activado por defecto), también al resto de servidores
de tu lista por UDP. El texto se divide en palabras que deben aparecer todas;
usa comillas para una frase exacta (`"los dragones"`).

La búsqueda global solo viaja **cifrada**, con la clave UDP que cada servidor
entrega en su respuesta de estado. Con la ofuscación obligatoria, los servidores
que no admiten UDP cifrado se omiten (la página de resultados dice cuántos);
con «Preferida», a esos se les pregunta en claro.

### Auditoría y página Registro

Con **Configuración → Auditoría** encendida, rustmule guarda lo que hace
(conexiones a servidores, mensajes del servidor, errores, baneos) en
`data/config/audit.log` y lo muestra en vivo en la página **Registro**, con
filtro por nivel y texto, pausa y descarga. El archivo solo lo lee tu usuario,
rota a los 5 MB y guarda una copia anterior (`audit.log.1`), así que nunca pasa
de unos 10 MB. «Detalle de protocolo» añade los pasos internos de cada conexión.

Ojo: el registro contiene IPs y nombres de archivo en claro en tu disco.
Apágalo cuando no lo necesites. Con la auditoría apagada no se escribe nada y
la API no sirve líneas.

### Variables de entorno


| Variable | Por defecto | Qué hace |
|---|---|---|
| `RUSTMULE_NICK` | `rustmule` | Nick que ven servidores y clientes |
| `RUSTMULE_TCP_PORT` | `4662` | Puerto de pares (HighID) |
| `RUSTMULE_UDP_PORT` | `4672` | Reservado para Kad |
| `RUSTMULE_API_ADDR` | `0.0.0.0:8080` (`127.0.0.1:18080` en escritorio) | Dónde escucha la API |
| `RUSTMULE_CORS_ORIGIN` | — | Origen permitido si sirves el frontal en otro dominio (`*` para cualquiera) |
| `RUSTMULE_API_TOKEN` | — | Contraseña: si se define, toda petición a la API debe llevarla (`Authorization: Bearer …` o `?token=`, admite codificación `%XX`). La app de Android pone una al azar; `rustmule para el movil.bat`, la que elijas |
| `RUSTMULE_WEB_DIR` | — (`web\` junto al programa en escritorio) | Carpeta con la web compilada para que la sirva el propio rustmuled, sin nginx |
| `RUSTMULE_DESKTOP` | `true` en Windows | Modo escritorio: carpetas junto al programa, API en `127.0.0.1:18080`, abre el navegador |
| `RUSTMULE_NO_BROWSER` | `false` | En modo escritorio, no abrir el navegador |
| `RUSTMULE_DATA_DIR` | `/data/config` | Estado persistente |
| `RUSTMULE_INCOMING_DIR` | `/data/downloads/incoming` | Descargas completas |
| `RUSTMULE_TEMP_DIR` | `/data/downloads/temp` | Descargas en curso |
| `RUSTMULE_SHARED_DIRS` | — | Carpetas extra compartidas, separadas por comas |
| `RUSTMULE_SERVERS` | — | Servidores iniciales `host:puerto`, separados por comas |
| `RUSTMULE_AUTO_CONNECT` | `false` | Conectar al arrancar y reconectar si se cae |
| `RUSTMULE_OBFUSCATION` | `required` | `required`: solo conexiones cifradas · `preferred`: cifra cuando se puede |
| `RUSTMULE_REQUIRE_INTERFACE` | — | Interfaz que debe existir para enviar nada (`tun0` con gluetun) |
| `RUSTMULE_PORT_FILE` | — | Fichero con el puerto que reenvía la VPN; se sigue en caliente |
| `RUSTMULE_ROTATE_USERHASH` | `true` | User hash nuevo en cada arranque |
| `RUSTMULE_SHARE_FILES` | `true` | Compartir los ficheros completos: anunciarlos (servidor y Kad) y servirlos cifrados. Antes `RUSTMULE_ANNOUNCE_SHARED` |
| `RUSTMULE_UPLOAD_LIMIT` | `50` | Límite de subida en KB/s para todas las subidas (`0` = sin límite) |
| `RUSTMULE_UPLOAD_SLOTS` | `3` | Clientes que pueden bajarse algo de ti a la vez |
| `RUSTMULE_ALLOW_PRIVATE_PEERS` | `false` | Permitir pares en LAN/loopback (solo para pruebas) |
| `RUSTMULE_MAX_CONNECTIONS` | `40` | Conexiones salientes simultáneas |
| `RUSTMULE_MAX_SESSIONS_PER_FILE` | `6` | Fuentes simultáneas por descarga |
| `RUSTMULE_KAD` | `true` | Conectar a la red Kad (solo cliente, solo cifrado) |
| `RUSTMULE_UPNP` | `false` | Abrir el puerto TCP y el UDP de Kad en el router con UPnP. Sin efecto (y bloqueada) con VPN |
| `RUSTMULE_AUDIT_LOG` | `false` | Registro de auditoría (`audit.log` y página Registro) |
| `RUSTMULE_AUDIT_VERBOSE` | `false` | Añadir el detalle de protocolo al registro |
| `RUST_LOG` | `info` | Nivel de log de la consola de Docker (no afecta al registro de auditoría) |

El frontal acepta `RUSTMULE_BACKEND` (URL del backend para nginx) y, en
desarrollo, `VITE_API_URL` si la API no está en el mismo origen.

## API

Todo cuelga de `/api`. Los errores devuelven `{"error": "…"}`. Mientras no
haya login, la API rechaza (403) cualquier petición que no venga de loopback,
de una red privada o de Tailscale.

| Método | Ruta | |
|---|---|---|
| GET | `/status` | Estado general y de la conexión |
| GET · POST | `/servers` | Listar · añadir `{host, port, name?}` |
| DELETE | `/servers/{id}` | Quitar (`id` = `host:puerto`) |
| POST | `/servers/import` | Cuerpo binario: un `server.met` |
| POST | `/servers/import/url` | `{url}`: descarga e importa un `server.met` (solo direcciones públicas) |
| POST | `/servers/{id}/connect` · `/connect` · `/disconnect` | Conexión |
| GET | `/server-messages` | Mensajes del servidor |
| POST | `/searches` | `{text, fileType?, minSize?, maxSize?, extension?}` → `{id}` |
| GET | `/searches/{id}` | Resultados |
| POST | `/searches/{id}/more` | Siguiente página |
| GET · POST | `/downloads` | Listar · añadir `{link}` o `{hash, name, size}` |
| DELETE | `/downloads/{hash}` | Cancelar |
| GET | `/files/{hash}` | Un fichero terminado (en descargas o en el histórico). Imágenes, audio, vídeo, texto plano y PDF se muestran en el navegador; el resto, `?download=1` o no, va como descarga. Siempre con `nosniff` y CSP `sandbox` (salvo PDF), porque lo eligió un desconocido y se sirve desde el origen de la web |
| GET | `/client` | `{openHere}`: si quien pregunta puede abrir ficheros en este equipo (modo escritorio y desde el propio ordenador) |
| POST | `/files/{hash}/open` | Abrirlo con el programa del sistema (solo si `openHere`; si no, 403) |
| POST | `/files/{hash}/reveal` | Mostrarlo seleccionado en su carpeta (ídem) |
| POST | `/folder/open` | Abrir la carpeta de descargas (ídem) |
| POST | `/files/{hash}/ticket` | `{action: "open"\|"reveal"}`: vale de un solo uso para `rustmule-abrir.exe` (solo instalado como servicio, desde el propio equipo; `GET /client` da `openWithHelper`) |
| POST | `/folder/ticket` | Vale para abrir la carpeta de descargas |
| GET | `/open-ticket/{vale}` | Lo canjea `rustmule-abrir.exe`: `{action, path}`. Solo desde el propio equipo y sin contraseña (el vale es la prueba) |
| POST | `/link-handler` | `{enabled}`: registrar o quitar rustmule como programa de los enlaces `ed2k://` (Windows, desde el propio ordenador; `GET /client` da `linkHandler`) |
| POST | `/downloads/{hash}/pause` · `/resume` | Pausar · reanudar |
| GET | `/shared` · POST `/shared/rescan` | Compartidos, con lo subido de cada uno |
| GET | `/uploads` | Subidas en curso y cola de espera |
| POST | `/downloads/clear-completed` | Quitar las completadas de la lista (no borra archivos) |
| GET · DELETE | `/history` | Histórico de descargas · vaciarlo |
| POST | `/history/remove` | Quitar entradas del histórico (`{"hashes": [...]}`) |
| GET · PUT | `/comments/{hash}` | Comentarios de un fichero · poner el tuyo (`{rating, comment}`) |
| POST | `/comments/{hash}/search` | Buscar comentarios en Kad (`{size}`) |
| GET · PUT | `/settings` | Ajustes editables, con bloqueos y límites · cambiar (solo los campos enviados) |
| GET | `/security` | Estado de seguridad: túnel, puerto, contadores, baneos |
| DELETE | `/security/bans/{ip}` | Retirar un baneo |
| GET | `/kad` | Estado de Kad |
| POST | `/kad/nodes` | Importar un `nodes.dat` (cuerpo binario) |
| POST | `/kad/nodes/url` | Descargar e importar un `nodes.dat` (`{"url": "…"}`) |
| GET | `/logs?after=<id>` | Líneas del registro de auditoría (vacío si está apagado) |
| GET | `/logs/download` | `audit.log` completo (404 si está apagado) |
| GET | `/ws` | WebSocket de eventos (`status`, `serversChanged`, `searchUpdated`, `downloadsChanged`, `logLine`, …) |

## Estructura

```
crates/
  ed2k-proto/     protocolo sin E/S: codec, tags, mensajes servidor y pares,
                  ofuscación (RC4/DH), hash, enlaces, server.met
  rustmule-core/  motor: conexión ofuscada al servidor, búsquedas, descargas,
                  almacenamiento confinado (cap-std), guardia de red, escucha de pares
  rustmuled/      binario: axum (REST + WebSocket), arranque y modo escritorio
frontend/         Vite + React + TypeScript + Tailwind v4 + shadcn/ui + TanStack Query
android/          app Android: ejecuta rustmuled o abre uno remoto en un WebView
windows/          lo que acompaña a rustmule.exe en el zip, y el instalador (installer/)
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

1. **Créditos** con identificación segura, para premiar a quien te sube.
2. **Red:** fuentes Kad detrás de cortafuegos mediante intermediario.
3. **Interfaz:** varios usuarios, estadísticas y gráficas de velocidad, categorías.
4. **Android:** más arquitecturas (32 bits, x86_64), opción de «solo wifi» y
   pedir la exención de batería desde la propia app.

## Contribuir

Las contribuciones son bienvenidas, también las hechas con ayuda de IA, que es
como nació el proyecto.

1. Abre un issue antes de cambios grandes, para hablarlo.
2. Haz un fork y una rama para tu cambio.
3. Antes de abrir el *pull request*, pasa las mismas comprobaciones que la CI:
   ```bash
   cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   cd frontend && npx oxlint src && npm run build
   ```
4. Escribe los commits con el formato
   [Conventional Commits](https://www.conventionalcommits.org/es/): el
   prefijo decide la siguiente versión (ver [Versiones](#versiones)). Explica
   en el cuerpo qué cambia y por qué. Si toca la seguridad (red, disco,
   cifrado), dilo y añade un test que lo demuestre.

## Versiones

rustmule sigue [versionado semántico](https://semver.org/lang/es/) y las
versiones salen solas con
[release-please](https://github.com/googleapis/release-please):

1. Cada commit en `master` empieza por un tipo:

   | Prefijo | Para | Efecto en la versión |
   |---|---|---|
   | `feat:` | una función nueva | sube la menor (0.**2**.0) |
   | `fix:` | una corrección | sube el parche (0.2.**1**) |
   | `feat!:` o `BREAKING CHANGE:` | un cambio incompatible | sube la mayor (mientras sea 0.x, la menor) |
   | `docs:`, `perf:`, `refactor:`, `test:`, `ci:`, `chore:` | lo demás | no publica versión por sí solo |

   Ejemplo: `fix: no perder la cola de descargas al reiniciar`.
2. Con cada push, release-please mantiene abierto un *pull request* de
   versión con el número siguiente y el `CHANGELOG.md` escrito a partir de
   los commits.
3. Al fusionar ese *pull request* se crea la etiqueta (`v0.2.0`), la versión en
   GitHub con sus notas, y se publican las imágenes Docker para amd64 y arm64.

La versión que estás usando aparece abajo a la izquierda en la interfaz.

Las vulnerabilidades no van en issues públicos: mira
[SECURITY.md](../SECURITY.md).

