> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Statistics

Cirquora guarda un pequeño registro local de cómo has usado Tor: qué direcciones IP de salida encontró y usó, cuánto tráfico pasó por el programa y por qué salida, y con qué frecuencia cambiaron las identidades. Se muestra en la pantalla **Statistics** de la aplicación y mediante `cirquora stats` ([CLI](cli.md#cirquora-stats)). Nada sale jamás de tu equipo.

Esta página describe la funcionalidad desde el lado del usuario.

## Qué se recopila

Solo hechos que se midieron:

- **Direcciones IP de salida de Tor**, halladas por los sondeos periódicos de salida de tus endpoints, con país, red (ASN y organización) y ciudad de la base de datos GeoIP local. Para cada salida: la primera y la última vez que se vio, cuántas veces un endpoint cayó en ella, cuánto tiempo la mantuvo un endpoint, y los bytes de entrada/salida y las conexiones que se le atribuyen.
- **Tráfico**: bytes de entrada y salida y el número de conexiones de clientes, por hora, por endpoint y por IP de salida.
- **Cambios de identidad**: cada vez que cambió la salida de un endpoint o se rotó su identidad («New IP», rotación automática, sustitución de una salida duplicada, un cambio natural de circuito visto por un sondeo).
- **Resultados de sondeos**: éxitos, fallos y tramos de latencia (hasta 350 ms, hasta 800 ms, más lento).
- **Cliente de Tor**: cuántas veces quedó listo y durante cuántos segundos estuvo listo.
- **Duplicados**: cuántas búsquedas de salida única terminaron con una salida duplicada sin resolver.
- **Datos de la red Tor**, solo cuando el motor puede saberlos: relés y relés de salida del consenso actual. Si no, la pantalla dice «no data».

## Qué nunca se recopila

- Destinos: ni dominios, ni URL, ni direcciones IP de los sitios que visitas, ni puertos.
- Clientes: ni direcciones de los programas o dispositivos que usan tu proxy.
- El contenido del tráfico.
- Nada sobre el usuario, la máquina o la red fuera de las direcciones de salida de Tor.

La base de datos no tiene ninguna columna para nada de esto y ninguna API lo acepta. El conjunto de pruebas comprueba el archivo de la base de datos, las exportaciones, los informes y el registro de actividad en busca de las direcciones de destino y de cliente de tráfico de prueba real.

## Cómo se atribuye el tráfico a una IP de salida

Tor no le dice a Cirquora qué relé de salida usó cada conexión individual. Por eso Cirquora atribuye los bytes de un endpoint a **la IP de salida que ese endpoint tenía en su último sondeo correcto** (el sondeo usa la misma clave de aislamiento que el tráfico del endpoint, así que mide los mismos circuitos). Trata el tráfico por IP como «atribuido aproximadamente a la última salida medida»:

- Justo antes de que cambie la salida de un endpoint, se traspasan los bytes movidos hasta ese momento, de modo que se quedan con la salida anterior.
- Los circuitos pueden cambiar entre dos sondeos; los bytes de ese intervalo van a la última salida medida.
- Los bytes de un endpoint que todavía no tiene una salida medida (por ejemplo, justo después de iniciarse, antes del primer sondeo) se cuentan en los totales y en un contador aparte de *unattributed*. Por tanto, las sumas por IP son iguales al total menos exactamente esa cantidad; no se adivina nada.
- Los totales son exactos: coinciden con los contadores de los endpoints. Los pocos bytes de la comprobación local de actividad que hace el propio daemon sobre un endpoint están incluidos en los totales de bytes (unos cinco bytes por comprobación), pero no en el recuento de conexiones, que cuenta solo las conexiones de clientes.

«Exit IPs found» es el número de **IP de salida distintas observadas por los sondeos**. El número de relés y de relés de salida del consenso actual se muestra a su lado como información de contexto cuando el motor la proporciona.

## Controles

Al final de la pantalla **Statistics** (o con `cirquora config set`):

| Ajuste | Predeterminado | Significado |
|---|---|---|
| `stats.enabled` | on | Recopila estadísticas localmente. Desactivarlo detiene el registro de inmediato; los datos existentes permanecen hasta que los borres. |
| `stats.retention_days` | 365 | Cuánto tiempo se conservan los datos (de 7 a 3650 días). Las filas más antiguas se eliminan automáticamente (al arrancar, una vez al día y de inmediato cuando acortas el periodo). |

- **Export** (JSON o CSV): la tabla de IP de salida, `cirquora stats export --format csv --out exits.csv`. Las celdas CSV que podrían interpretarse como fórmulas de hoja de cálculo se neutralizan.
- **Clear statistics**: elimina todo (`cirquora stats reset --yes`). El tamaño de la base de datos está acotado por el periodo de retención y por topes estrictos de filas, sea cual sea el tráfico.

## Para integradores

Las estadísticas están agregadas (filas por hora y por día), no son eventos. El daemon las escribe por lotes sin tocar la ruta del tráfico.

- Comandos IPC (consulta `crates/cirquora-ipc/src/proto.rs`): `stats_report {range, exit_sort, limit, tz_offset_minutes}`, `stats_overview`, `stats_exit_ips {sort, limit, offset, search}` (responde `{rows, total}`), `stats_export {format}` (responde `{format, text}`; el daemon rechaza exportaciones superiores a 48 MiB), `stats_reset`. Tema de eventos `stats`: `stats_updated`, como máximo una vez cada 5 s y solo cuando se registró algo.
- Comandos de la aplicación de escritorio: `stats_report`, `stats_overview`, `stats_exit_ips` (solo filas), `stats_export` (texto), `stats_reset`; evento `cirquora://stats-updated`.
- API HTTP (solo lectura): `GET /v1/stats/overview`, `GET /v1/stats/report?range=` ([API](../../api.md#statistics)).
- Rangos de tiempo: day (intervalos de una hora), week (6 horas), month (diario), year (semanal), all (meses naturales). El mapa de calor usa el desfase UTC del visor (`tz_offset_minutes`; UTC por HTTP).
- Las fuentes de eventos son los ids de endpoint y, para el system mode, `lane:N`; todas pasan por el único registrador del daemon (`Manager::stats_recorder()`).
