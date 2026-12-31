<p align="center">
  <img src="docs/logo.png" alt="rustmule" width="200">
</p>

<h1 align="center">rustmule</h1>

<p align="center">
  <a href="https://github.com/circuncidador/rustmule/actions/workflows/ci.yml"><img src="https://github.com/circuncidador/rustmule/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/licencia-MIT%20%2F%20Apache--2.0-blue" alt="Licencia MIT o Apache-2.0">
  <img src="https://img.shields.io/badge/rust-1.88%2B-orange" alt="Rust 1.88+">
</p>

<p align="center">
  <b>Un programa como eMule, hecho de nuevo y pensado para que sea fácil y seguro.</b><br>
  Para Windows y para el móvil Android. Se usa desde el navegador.
</p>

<p align="center">
  <img src="docs/screenshots/transferencias.png" alt="Transferencias en rustmule" width="860">
</p>

## Qué es

rustmule sirve para **buscar y descargar archivos de la red de eMule**, y para
compartir con los demás lo que ya has descargado. Si alguna vez usaste eMule,
es lo mismo con una cara más moderna.

No hace falta saber nada de informática. Elige dónde quieres usarlo:

- [**En un ordenador con Windows**](#en-windows)
- [**En el móvil (Android)**](#en-el-móvil-android), solo o como mando del
  ordenador
- [**En un servidor, NAS o Raspberry Pi con Docker**](docs/DOCKER.md), con VPN
  integrada (para quien ya maneja Docker)

Y después sigue [**Primeros pasos**](#primeros-pasos).

## En Windows

Funciona en Windows 10 y 11. Hay dos formas; si dudas, usa el instalador.

### Con el instalador (recomendado)

rustmule queda instalado y **funcionando siempre**: arranca solo al
encender el ordenador, sin ventanas abiertas, aunque no hayas iniciado
sesión.

1. **Descarga el instalador.** Entra en la
   [página de la última versión](https://github.com/circuncidador/rustmule/releases/latest) y, abajo, en **Assets**, pulsa el
   archivo que termina en **`windows-instalador.exe`**.
2. **Ábrelo** con doble clic. Si sale **«Windows protegió su PC»**, pulsa
   **Más información** y **Ejecutar de todas formas** (sale porque el
   programa es nuevo y no lo vende ninguna empresa). Cuando Windows pregunte
   si quieres permitir que haga cambios, di que **Sí**.
3. **Sigue el asistente.** Te preguntará **dónde guardar las descargas**: si
   no sabes, deja la que viene. Pulsa **Siguiente** hasta **Instalar**.
4. **Listo.** Al terminar se abre rustmule en tu navegador. A partir de
   ahora, ábrelo desde el **menú Inicio → rustmule** (o escribe
   **`http://127.0.0.1:18080`** en el navegador).

Para abrir lo que has descargado, haz **doble clic** sobre ello en
**Transferencias** o en **Histórico**. La primera vez, el navegador te
preguntará si quieres **abrir rustmule-abrir**: marca **Permitir siempre** y
pulsa **Abrir**.

**Para actualizar**, descarga el instalador nuevo y ábrelo: se instala
encima, sin perder nada.

### Sin instalar (zip)

Para probarlo o llevarlo en un USB. Funciona mientras tengas su ventana
abierta.

1. **Descarga el programa.** En la
   [página de la última versión](https://github.com/circuncidador/rustmule/releases/latest), en **Assets**, pulsa el archivo que
   termina en **`windows.zip`**. Se guardará en tu carpeta **Descargas**.

2. **Descomprímelo.** Ve a tu carpeta **Descargas**, haz clic con el botón
   derecho sobre el archivo y elige **Extraer todo…** y luego **Extraer**.
   Aparece una carpeta **rustmule**. Puedes moverla donde quieras, por
   ejemplo al **Escritorio**.

   > No lo abras sin descomprimir (con doble clic dentro del zip): no
   > funcionaría bien.

3. **Ábrelo.** Dentro de la carpeta **rustmule**, haz doble clic en
   **rustmule** (o **rustmule.exe**).

   - Si sale una ventana azul que dice **«Windows protegió su PC»**, pulsa
     **Más información** y después **Ejecutar de todas formas**. Sale porque
     el programa es nuevo y no lo vende ninguna empresa, no porque sea
     peligroso.
   - Si el **Firewall de Windows** pregunta, deja marcada **Redes privadas** y
     pulsa **Permitir acceso**. Así otros usuarios pueden enviarte archivos.

4. **Listo.** Se abre una **ventana negra** y, a los pocos segundos, rustmule
   en tu navegador. Si el navegador no se abre solo, escribe esta dirección
   en él: **`http://127.0.0.1:18080`**

   > La ventana negra **es el programa**: déjala abierta (puedes
   > minimizarla). Si la cierras, rustmule se para.

**¿Dónde están mis descargas?** En la carpeta **Descargas** que hay *dentro*
de la carpeta **rustmule**. Para abrir una, haz **doble clic** sobre ella en
**Transferencias** o en **Histórico** (o pulsa **Configuración → Abrir**).
Puedes cambiarla en **Configuración → Elegir carpeta**.

**La próxima vez**, solo tienes que repetir el paso 3. Para tenerlo más a
mano: clic derecho en **rustmule.exe** → **Mostrar más opciones** → **Enviar
a** → **Escritorio (crear acceso directo)**.

## En el móvil (Android)

Funciona en casi todos los móviles Android de los últimos años (Android 8 o
superior).

1. **Descarga la app** desde el navegador del móvil: entra en la
   [página de la última versión](https://github.com/circuncidador/rustmule/releases/latest), y en **Assets** pulsa el archivo que
   termina en **`.apk`**.
2. **Instálala**: abre el archivo descargado. Si el móvil dice que no permite
   instalar apps de este origen, pulsa **Ajustes**, activa **Permitir de esta
   fuente** y vuelve atrás.
3. **Ábrela.** Te preguntará **¿Dónde está tu rustmule?**:

   - **Usar en este móvil**: rustmule entero funciona en el teléfono, sin
     ordenador. Te preguntará **dónde guardar las descargas**: elige
     **Descargas › rustmule**. Android te llevará a una pantalla para activar
     **Permitir acceso para gestionar todos los archivos**: actívalo y vuelve
     atrás. Así encontrarás lo que bajes en la app **Archivos** (o **Mis
     archivos**), en **Descargas › rustmule**, y lo verán la galería y el
     reproductor de música.

     Cuando te pida permiso para mostrar **notificaciones**, dile que sí: esa
     notificación es la que lo mantiene funcionando con la pantalla apagada.
     Para que el móvil no lo corte, ve a **Ajustes → Aplicaciones → rustmule →
     Batería** y elige **Sin restricciones**. Gasta batería y datos: mejor
     con wifi y enchufado.
   - **Conectar a mi ordenador**: el móvil hace de mando a distancia del
     rustmule de tu ordenador (lo que descargues se guarda en el ordenador).
     Mira [cómo hacerlo](#manejar-el-ordenador-desde-el-móvil).

Para cambiar de modo o de **carpeta de descargas** (también a la tarjeta SD):
**mantén pulsado el icono** de rustmule y elige **Ajustes de rustmule**, o
ve a **Configuración → Carpeta de descargas → Cambiar carpeta** dentro de la
app.

Para abrir algo que has bajado, tócalo **dos veces** en **Transferencias** o
en **Histórico**, o pulsa su botón de abrir: se abre con la app que toque
(vídeos, música, PDF…). Si usas el móvil como mando del ordenador, ese botón
lo descarga al móvil (en **Descargas › rustmule**) y lo abre al terminar.

Para cerrar rustmule en el móvil, baja la barra de notificaciones y pulsa
**Salir** en la de rustmule.

### Manejar el ordenador desde el móvil

El móvil y el ordenador tienen que estar **conectados a la misma wifi**.

1. En el ordenador, cierra rustmule si está abierto (cierra su ventana
   negra). Después, dentro de la carpeta **rustmule**, haz doble clic en
   **rustmule para el movil**.
2. Te pedirá que **elijas una contraseña**. Inventa una (no uses la de tu
   correo) y pulsa **Enter**. Sirve para que nadie más de tu wifi pueda
   manejar tu rustmule.
3. La ventana negra te mostrará una dirección parecida a
   **`http://192.168.1.20:18080`**. Escríbela en la app del móvil, en
   **Conectar a mi ordenador**, y pulsa el botón.
4. La primera vez, el móvil te pedirá la contraseña del paso 2.

Mientras quieras usarlo desde el móvil, abre siempre rustmule con **rustmule
para el movil** en vez de con **rustmule.exe**.

## Primeros pasos

La primera vez hay que decirle a rustmule dónde está la red. Es solo un
momento:

1. Ve a **Kad** (en el menú) y pulsa **Descargar e importar**. Espera un par
   de minutos a que ponga **Conectado**.
2. Ve a **Servidores** y pulsa **Descargar lista de servidores**. Después
   pulsa **Conectar**, arriba.
3. Ve a **Buscar**, escribe lo que quieres y pulsa **Buscar**. Los resultados
   van apareciendo poco a poco.
4. Pulsa **Descargar** en el que quieras. Lo verás avanzar en
   **Transferencias**.
5. Cuando ponga **Completa**, haz **doble clic** sobre ella para abrirla.

   > Si lo que has bajado es un **programa** (`.exe`, `.apk`…), rustmule te
   > avisará antes de abrirlo: es la forma típica de colar un virus.

### Enlaces ed2k de páginas web

Muchas webs comparten archivos con enlaces que empiezan por `ed2k://`. Puedes
hacer que, al pulsarlos, la descarga se añada directamente a rustmule:

- **En Windows**: ve a **Configuración → Enlaces ed2k** y activa **Abrir los
  enlaces ed2k con rustmule** (solo hace falta una vez). La primera vez que
  pulses un enlace, el navegador te preguntará si quieres abrir rustmule:
  marca **Permitir siempre** y pulsa **Abrir**.
- **En el móvil**: no hay que activar nada. Al tocar un enlace ed2k, el
  navegador te ofrecerá **abrirlo con rustmule**. Funciona también si usas el
  móvil como mando del ordenador: la descarga se añade en el ordenador.

Consejos:

- Fíjate en las **fuentes**: cuantas más tenga un archivo, antes bajará.
- Si un resultado tiene la etiqueta roja **Falso o corrupto**, otros usuarios
  avisan de que no es lo que dice ser. Pulsa el icono de comentarios para
  leerlos.
- Las descargas grandes pueden tardar horas o días: es normal en esta red.
- Lo que descargas se comparte a su vez con los demás. Puedes cambiar cuánto
  subes en **Configuración**.

## Preguntas frecuentes

**¿Puedo guardar las descargas en otro sitio, o compartir más carpetas?** Sí.
En **Configuración**, pulsa **Elegir carpeta** en «Carpeta de descargas» o en
«Carpetas compartidas», entra en la carpeta que quieras, pulsa **Elegir esta
carpeta** y después **Guardar**. No hace falta saber cómo se llama. Lo que ya
habías descargado se queda donde estaba. Si lo instalaste con el instalador y
te dice que no puede escribir en esa carpeta, elige una de otro disco o que no
esté dentro de tu carpeta de usuario.

**¿Por qué sale un archivo en rojo al buscar?** Porque ya lo descargaste: está
en el **Histórico**. Así no lo bajas dos veces.

**¿Puedo ordenar las listas?** Sí: pulsa el título de una columna (Nombre,
Tamaño, Fuentes…). Otro clic le da la vuelta. rustmule recuerda cómo dejaste
ordenada cada lista.

**¿Es seguro?** rustmule solo escribe en sus propias carpetas, comprueba cada
trozo de lo que descarga y cifra siempre sus conexiones. Aun así, **ten
cuidado con lo que abres**: un archivo descargado puede traer un virus, como
pasaba con eMule. Desconfía de los «vídeos» que terminan en `.exe`.

**¿Se ve lo que descargo?** Las conexiones van cifradas, pero los demás
usuarios ven tu dirección de internet, como en eMule. Si quieres ocultarla,
usa una VPN (por ejemplo, la app de ProtonVPN). La versión para Docker la
trae integrada (ver [rustmule en Docker](docs/DOCKER.md)).

**Pone «LowID». ¿Pasa algo?** Funciona igual, pero algo más despacio, porque
tu router no deja entrar a otros usuarios. Lo más fácil: ve a
**Configuración**, activa **Abrir los puertos con UPnP** y pulsa **Guardar**.
rustmule le pedirá al router que abra el puerto, y debajo te dirá si lo ha
conseguido. Si pone que no hay router con UPnP, actívalo en la configuración
del router o abre allí el puerto a mano. Si no sabes, puedes dejarlo así.

**No encuentra nada.** Comprueba que arriba ponga **HighID** o **LowID**
(conectado a un servidor) y que **Kad** esté **Conectado**. Si no, repite los
[primeros pasos](#primeros-pasos).

**La app del móvil se cierra sola.** Al volver a abrirla verás la pantalla
**«rustmule se cerró por un error»**. Pulsa **Compartir informe** y envíalo
(por ejemplo, abriendo un
[issue](https://github.com/circuncidador/rustmule/issues)): así se puede
arreglar. Luego pulsa **Volver a abrir rustmule**.

**¿Cómo lo actualizo?** Con el instalador, descarga el nuevo y ábrelo: se
instala encima. Con el zip, descomprime el nuevo y copia dentro de la carpeta
nueva las carpetas **datos** y **Descargas** de la antigua. En el móvil,
instala la apk nueva encima de la anterior.

**¿Cómo lo desinstalo?** Si lo instalaste, desde **Configuración de Windows →
Aplicaciones → rustmule → Desinstalar**: tus descargas se quedan donde
estaban. Con el zip, borra la carpeta **rustmule** (antes, saca de
**Descargas** lo que quieras guardar). En el móvil, desinstala la app como
cualquier otra.

## Sobre el proyecto

rustmule nació como **un proyecto para empezar a jugar con la IA**: ver hasta
dónde se puede llegar construyendo software real mano a mano con un asistente
de programación. Casi todo el código lo ha escrito
[Claude](https://www.anthropic.com/claude) (Anthropic) a partir de
indicaciones, revisiones y pruebas de una persona, que ha decidido el diseño,
las prioridades y qué se daba por bueno.

Se conecta a la red eD2k real, se ha probado contra aMule y tiene una batería
de tests. Aun así, es un proyecto personal y experimental: si ves algo raro,
[abre un issue](https://github.com/circuncidador/rustmule/issues).

**¿Sabes de informática?** Docker con VPN y *kill switch* tiene su guía en
[**docs/DOCKER.md**](docs/DOCKER.md); cómo está hecho, seguridad,
configuración, API y cómo contribuir están en
[**docs/AVANZADO.md**](docs/AVANZADO.md).

## Capturas

| Transferencias | Buscar, con valoraciones e información adicional |
|---|---|
| <img src="docs/screenshots/transferencias.png" alt="Transferencias con limpiar completadas y comentarios" width="420"> | <img src="docs/screenshots/buscar.png" alt="Resultados de búsqueda con valoraciones" width="420"> |

| Información de un resultado | Comentarios y valoración |
|---|---|
| <img src="docs/screenshots/informacion.png" alt="Información adicional de un resultado" width="420"> | <img src="docs/screenshots/comentarios.png" alt="Ventana de comentarios" width="420"> |

| Subidas y cola de espera | Histórico |
|---|---|
| <img src="docs/screenshots/subidas.png" alt="Subidas en curso y cola" width="420"> | <img src="docs/screenshots/historico.png" alt="Histórico de descargas" width="420"> |

| Seguridad | Registro de auditoría |
|---|---|
| <img src="docs/screenshots/seguridad.png" alt="Panel de seguridad" width="420"> | <img src="docs/screenshots/registro.png" alt="Registro en vivo" width="420"> |

En el móvil (la web y la app de Android):

| Transferencias | Menú | Buscar |
|---|---|---|
| <img src="docs/screenshots/movil-transferencias.png" alt="Transferencias en el móvil" width="230"> | <img src="docs/screenshots/movil-menu.png" alt="Menú en el móvil" width="230"> | <img src="docs/screenshots/movil-buscar.png" alt="Buscar en el móvil" width="230"> |

Las capturas están hechas en un entorno de pruebas, no con la red real.

## Aviso legal

rustmule es una herramienta para la red eD2k, igual que eMule o aMule. Úsala
para compartir y descargar contenido que tengas derecho a compartir y
descargar, y respeta las leyes de tu país. Una VPN protege tu privacidad, pero
no convierte en legal lo que no lo es.

Este proyecto no está afiliado a eMule, aMule, ProtonVPN ni Anthropic. Se
entrega tal cual, sin garantías (ver la licencia).

## Agradecimientos

- **eMule** y **aMule**, por más de veinte años manteniendo viva la red eD2k.
  El código de aMule ha servido de referencia para entender el protocolo.
- [gluetun](https://github.com/qdm12/gluetun), la VPN con *kill switch* que
  protege el contenedor.
- [shadcn/ui](https://ui.shadcn.com), [Tailwind CSS](https://tailwindcss.com)
  y [TanStack Query](https://tanstack.com/query) en la interfaz;
  [tokio](https://tokio.rs), [axum](https://github.com/tokio-rs/axum) y
  [cap-std](https://github.com/bytecodealliance/cap-std) en el backend.
- [rust-skills](https://github.com/leonardomso/rust-skills), las reglas de
  estilo que sigue el código Rust.
- [Claude](https://www.anthropic.com/claude), el asistente con el que se ha
  escrito.

## Licencia

A tu elección, cualquiera de estas dos:

- [MIT](LICENSE-MIT)
- [Apache 2.0](LICENSE-APACHE)

rustmule es una implementación propia del protocolo eD2k; no contiene código
de eMule ni de aMule.

Salvo que digas lo contrario, cualquier contribución que envíes se publicará
con esas mismas dos licencias, sin condiciones adicionales.

## Informar de vulnerabilidades

Si encuentras una vulnerabilidad, no abras un issue público: lee
[SECURITY.md](SECURITY.md).
