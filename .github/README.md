# Aeri con Spotify

Fork **no oficial** de [Aeri (ytm-rs)](https://github.com/grapedjuice/ytm-rs) para Windows de 64 bits. No tiene relación con los autores del original, con Spotify ni con YouTube.

## Qué añade

- Un interruptor **YouTube | Spotify** junto al logo, que cambia el inicio, la biblioteca, las playlists y la búsqueda.
- Canciones de Spotify reproducidas con [Soloist](https://developer.spotify.com/dashboard/soloist), el reproductor de Spotify. Hacen falta Spotify Premium y una clave propia de Soloist.
- **Enriquecer**: un botón junto al aleatorio que intercala canciones recomendadas en lo que suena, sin cambiar la playlist.

Soloist no se incluye aquí: la app lo descarga del servidor de Spotify la primera vez y lo renueva antes de que caduque.

## Instalar

1. Descarga `aeri-portable-….zip` de la [última versión](https://github.com/Luckyserval/aeri-spotify/releases/latest) y descomprímelo en una carpeta propia.
2. Abre `ytm-rs.exe`. Los datos se guardan en la carpeta `data`, al lado.

La app se actualiza sola desde este fork. Cada día se busca una versión estable nueva del original; si aparece, se une con estos cambios, se prueba y se publica.

## Licencia

[GPL-3.0](../LICENSE), como el original. Los cambios de este fork empezaron en diciembre de 2026 y se ven en el historial de la rama `mis-mejoras`. El README del original está en [README.md](../README.md).
