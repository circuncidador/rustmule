# Política de seguridad

rustmule está pensado para que tu actividad en eD2k no se pueda rastrear y
para que nada salga de las carpetas que configures. Un fallo en eso es un
fallo de seguridad, y lo tratamos como tal.

## Cómo informar

**No abras un issue público.** Usa el aviso privado de GitHub:
pestaña **Security** del repositorio → **Report a vulnerability**.

Incluye, si puedes:

- qué versión o commit usas y cómo lo ejecutas (Docker con o sin VPN, WSL2…);
- los pasos para reproducirlo;
- qué consigue un atacante (ver tu IP real, leer o escribir fuera de las
  carpetas, saber qué buscas o descargas, colgar el cliente…).

Responderé en cuanto pueda. Cuando haya arreglo, se publicará con una nota que
te mencione, salvo que prefieras no aparecer.

## Qué cuenta como vulnerabilidad

- Tráfico eD2k que salga sin cifrar cuando la ofuscación es obligatoria, o que
  salga fuera del túnel VPN.
- Búsquedas o nombres de archivo que viajen en claro.
- Lectura, escritura o borrado fuera de `incoming`, `temp` o las carpetas
  compartidas configuradas.
- Que un servidor o cliente remoto pueda ejecutar código, agotar memoria o
  disco, o colgar el proceso.
- Acceso a la API desde fuera del equipo sin que lo hayas configurado.

## Qué no

- Que el servidor eD2k al que te conectas vea lo que buscas: es inherente al
  protocolo. Por eso la VPN.
- Lo que muestre el registro de auditoría cuando tú lo activas: guarda IPs y
  nombres de archivo a propósito, y la interfaz te avisa.
