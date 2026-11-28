<div align="center">

<img src="assets/ez-droid-share.svg" width="112" alt="ícono de ez-droid-share">

# ez-droid-share

**Quick Share para Linux.** Envía y recibe archivos entre tu PC y tu teléfono Android,
sin cables, sin nube y sin instalar nada en el teléfono.

[![Licencia: MIT](https://img.shields.io/badge/licencia-MIT-10b981.svg)](LICENSE)
![Rust](https://img.shields.io/badge/hecho%20con-Rust-dea584.svg)
![Linux](https://img.shields.io/badge/plataforma-Linux-0ea5e9.svg)
![Estado](https://img.shields.io/badge/estado-beta-f59e0b.svg)

<img src="docs/screenshots/enviar.png" width="31%" alt="Pestaña Enviar">&nbsp;
<img src="docs/screenshots/solicitud.png" width="31%" alt="Solicitud entrante con PIN">&nbsp;
<img src="docs/screenshots/ajustes.png" width="31%" alt="Pestaña Ajustes">

</div>

---

## ¿Qué es?

Android trae **Quick Share** (antes *Nearby Share*) para mandar fotos, videos y
documentos a dispositivos cercanos. Google solo publica la app para Windows y
ChromeOS. **ez-droid-share** implementa el mismo protocolo desde cero en Rust,
así que tu PC con Linux aparece en el menú *Compartir* de Android como cualquier
otro dispositivo, y tú puedes mandarle archivos al teléfono desde la PC.

Todo viaja directo por tu red local, **cifrado de punta a punta** (UKEY2 +
AES-256-CBC + HMAC-SHA256, el mismo esquema que usa Android). No pasa nada por
servidores de Google ni de nadie más.

## Características

- 📥 **Recibir** archivos, enlaces y texto desde cualquier Android con Quick Share.
- 📤 **Enviar** archivos de la PC al teléfono: arrástralos a la ventana o elígelos con el selector.
- 🔔 **Notificaciones** con botones *Aceptar* / *Rechazar*. Puedes responder sin abrir la ventana.
- 🔐 **PIN de verificación** de 4 dígitos, el mismo que muestra el teléfono, para confirmar con quién hablas.
- 📡 **Despierta a los teléfonos cercanos** con la misma señal Bluetooth LE que usa Android, para que aparezcan sin que tengas que abrir «Recibir» en ellos.
- 🧭 **Bandeja del sistema**: al cerrar la ventana se queda escuchando en segundo plano.
- 🚀 **Arranque automático** al iniciar sesión (activado por defecto, se puede apagar).
- ⚙️ **Configurable**: nombre visible, carpeta de descargas (por defecto *Descargas*), puerto fijo y visibilidad.
- 🛡️ **Seguro con lo que recibe**: limpia los nombres de archivo (nada de `../../`), nunca sobrescribe (`foto (1).jpg`) y borra los archivos a medias si la transferencia se cancela.
- 📶 **Funciona aunque tu router bloquee el multicast.** Muchos routers no pasan el mDNS del cable al Wi-Fi y por eso la PC «desaparece» de Quick Share. ez-droid-share también contesta directo (unicast) a la IP del teléfono que pregunta.
- 🐳 **Ignora interfaces virtuales** (Docker, VPN, VMs) al anunciarse, para que el teléfono no intente conectarse a IPs inalcanzables.

## Instalación

### 1. Dependencias de compilación

| Distro | Comando |
|---|---|
| Arch / CachyOS / Manjaro | `sudo pacman -S --needed rust protobuf dbus pkgconf` |
| Debian / Ubuntu | `sudo apt install cargo protobuf-compiler libdbus-1-dev pkg-config` |
| Fedora | `sudo dnf install cargo protobuf-compiler dbus-devel pkgconf-pkg-config` |

En tiempo de ejecución usa **BlueZ** (Bluetooth, opcional) y **xdg-desktop-portal**
(para el selector de archivos), que ya vienen en cualquier escritorio moderno.

### 2. Compilar e instalar

```bash
git clone https://github.com/Epictrolloleante/ez-droid-share.git
cd ez-droid-share
./install.sh
```

El instalador **no usa sudo**. Hace esto:

1. Compila en modo *release* e instala el binario en `~/.local/bin/ez-droid-share`.
2. Agrega el ícono y el lanzador al menú de aplicaciones.
3. Activa el **arranque automático** al iniciar sesión.
4. Arranca la app en la bandeja del sistema.

Para desinstalar: `./install.sh --uninstall`.

### 3. Abrir el puerto en el firewall (solo si usas uno)

Para **recibir**, el teléfono necesita conectarse a tu PC. Si tienes `ufw` o
`firewalld` activo, abre el puerto (por defecto **9310**) y mDNS:

```bash
# ufw
sudo ufw allow 9310/tcp && sudo ufw allow 5353/udp

# firewalld
sudo firewall-cmd --permanent --add-port=9310/tcp --add-service=mdns && sudo firewall-cmd --reload
```

Enviar no necesita abrir nada.

## Cómo se usa

### Recibir del teléfono

1. Deja ez-droid-share abierto o en la bandeja, con el indicador **● Visible**.
2. En el teléfono: **Compartir → Quick Share** y elige tu PC (aparece con el nombre de tu equipo).
3. En la PC sale una notificación y una tarjeta con el **PIN**. Comprueba que coincida con el del teléfono y pulsa **Aceptar**.
4. Los archivos quedan en tu carpeta de **Descargas** (o la que elijas en Ajustes). Los enlaces y textos se muestran en *Actividad* con botones para copiar o abrir.

<p align="center"><img src="docs/screenshots/solicitud.png" width="360" alt="Solicitud entrante"></p>

### Enviar al teléfono

1. Abre la pestaña **Enviar**.
2. **Arrastra archivos** a la ventana o pulsa **Elegir archivos…**.
3. Tu teléfono aparece en *Dispositivos cercanos*. Pulsa **Enviar ➜**.
4. Acepta en el teléfono. El progreso se ve en la pestaña **Actividad**.

> Si el teléfono no aparece, abre Quick Share en él y toca **Recibir**, o pon su
> visibilidad en **Todos**. En modo *Solo contactos* Android se anuncia sin
> nombre, y sin una cuenta de Google no hay forma de saber quién es.

<p align="center"><img src="docs/screenshots/actividad.png" width="360" alt="Pestaña Actividad"></p>

### Ajustes

| Ajuste | Por defecto | Qué hace |
|---|---|---|
| Nombre visible | nombre de tu equipo | Cómo te ven los demás en Quick Share. |
| Visible para otros | sí | Si está apagado, nadie puede enviarte archivos (tú sí puedes enviar). |
| Guardar en | `~/Descargas` | Carpeta donde se guarda lo recibido. |
| Compartir por | Wi-Fi | Medio de transferencia. *Solo Bluetooth* aparece como «próximamente» (ver [limitaciones](#limitaciones)). |
| Puerto | 9310 | Puerto TCP fijo para recibir. Es fijo para que puedas abrirlo en el firewall. |
| Abrir al iniciar sesión | sí | Arranca oculto en la bandeja al entrar a tu sesión. |
| Minimizar a la bandeja | sí | Cerrar la ventana la esconde en la bandeja en lugar de salir. |

Los ajustes se guardan en `~/.config/ez-droid-share/config.toml`.

### Desde la terminal

```bash
ez-droid-share               # abre la ventana (o muestra la que ya está abierta)
ez-droid-share --background  # arranca oculto en la bandeja
RUST_LOG=ez_droid_share_core=debug ez-droid-share   # registro detallado del protocolo
```

## Solución de problemas

<details>
<summary><b>El teléfono no ve mi PC</b></summary>

- PC y teléfono deben estar en la **misma red** (ojo con las redes de invitados y el «aislamiento de clientes» del router).
- ¿La PC va por **cable** y el teléfono por **Wi-Fi**? Muchos routers no pasan el multicast del cable al Wi-Fi. Para eso ez-droid-share responde también por unicast; si usas otra app de Quick Share y «antes sí funcionaba», probablemente es esto.
- Revisa el firewall (ver arriba): tienen que estar abiertos el **puerto TCP** y **5353/udp** (mDNS).
- En el teléfono: **Bluetooth y Ubicación encendidos**. Android no busca dispositivos sin ellos, aunque la transferencia vaya por Wi-Fi.
- En Quick Share del teléfono → *Uso de datos*: si está en **«Sin Internet»** no busca por la red Wi-Fi. Cámbialo a «Solo Wi-Fi».
- Si otra app de Quick Share (Packet, RQuickShare) está abierta al mismo tiempo, el teléfono puede ver las dos; ciérrala para evitar confusiones.

</details>

<details>
<summary><b>Mi PC no ve el teléfono</b></summary>

- Abre Quick Share en el teléfono y toca **Recibir**: así se anuncia aunque no detecte la señal Bluetooth.
- La señal BLE necesita **Bluetooth encendido en la PC** (`bluetoothctl show` → `Powered: yes`). Si no está, la app lo avisa abajo en la ventana.

</details>

<details>
<summary><b>No veo el ícono en la bandeja</b></summary>

La bandeja usa el estándar *StatusNotifierItem*. KDE Plasma, XFCE, Cinnamon y
otros lo soportan de serie. En GNOME instala la extensión
[AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/).

</details>

<details>
<summary><b>¿Por qué la ventana usa XWayland?</b></summary>

En Wayland una aplicación no puede ocultar su propia ventana, y eso hace falta
para «minimizar a la bandeja». Si prefieres Wayland nativo (y no usas la
bandeja), arranca con `EDS_FORCE_WAYLAND=1 ez-droid-share`.

</details>

## Cómo funciona

```
 Teléfono (emisor)                                   PC (receptor)
 ─────────────────                                   ─────────────
  BLE 0xFE2C  ··· «alguien está compartiendo» ···▶   (opcional)
  mDNS        ◀── _FC9F5ED42C8A._tcp (nombre, tipo, puerto) ── multicast + unicast
  TCP connect ──────────────────────────────────────▶ :9310
  ConnectionRequest + UKEY2 (ECDH P-256)  ◀────────▶  mismo PIN en ambos lados
  ══════════════ todo lo demás va cifrado (AES-256-CBC + HMAC) ══════════════
  PairedKeyEncryption / Result            ◀────────▶
  Introduction (lista de archivos) ─────────────────▶ notificación → Aceptar
                                    ◀──────────────── Response: ACCEPT
  Payload chunks de 512 KiB ────────────────────────▶ ~/Descargas/…
  Disconnection ────────────────────────────────────▶
```

El código está dividido en dos crates:

| Crate | Contenido |
|---|---|
| [`ez-droid-share-core`](crates/ez-droid-share-core) | El protocolo, sin interfaz: mDNS (multicast y unicast), BLE, UKEY2, SecureMessage, payloads, recepción y envío. Se puede usar como librería. |
| [`ez-droid-share`](crates/ez-droid-share) | La app gráfica ([egui](https://github.com/emilk/egui)), la bandeja ([ksni](https://github.com/iovxw/ksni)), las notificaciones y los ajustes. |

## Limitaciones

- **Transferencia solo por Wi-Fi / red local.** Android también puede transferir
  por Bluetooth clásico, Wi-Fi Direct o un hotspot, pero esa parte del protocolo
  no está documentada públicamente. Por eso «Solo Bluetooth» aparece en Ajustes
  como *próximamente*. El Bluetooth sí se usa para despertar a los teléfonos cercanos.
- **Visibilidad «Solo contactos»** no está soportada: requiere certificados
  ligados a una cuenta de Google.
- No envía **carpetas** completas ni texto suelto todavía, solo archivos.
- Probado en ambos sentidos con Android 16 (Honor 200), en KDE Plasma 6 sobre
  CachyOS, con la PC por cable y el teléfono por Wi-Fi. Los reportes con otros
  equipos son bienvenidos en *Issues*.

## Desarrollo

```bash
cargo test                                   # pruebas unitarias + transferencia de punta a punta por localhost
cargo run -p ez-droid-share                  # la app
cargo run -p ez-droid-share-core --example cli -- discover          # buscar dispositivos
cargo run -p ez-droid-share-core --example cli -- send pixel foto.jpg  # enviar
cargo run -p ez-droid-share-core --example cli -- receive 9310        # recibir aceptando todo
```

Las pruebas de `tests/loopback.rs` levantan dos instancias que se mandan archivos
entre sí con el protocolo completo, y comprueban el contenido, el PIN y el caso de rechazo.

## Créditos

- [**NearDrop**](https://github.com/grishka/NearDrop) de *grishka*: la documentación del
  protocolo ([PROTOCOL.md](https://github.com/grishka/NearDrop/blob/master/PROTOCOL.md))
  y la recopilación de los `.proto`, sin las cuales este proyecto no existiría.
- [**RQuickShare**](https://github.com/Martichou/rquickshare) y [**Packet**](https://github.com/nozwock/packet):
  la inspiración para llevar Quick Share a Linux.
- Los archivos de [`proto/`](proto) vienen de Chromium y son © Google LLC bajo Apache-2.0.

ez-droid-share es un proyecto independiente, sin relación con Google.
«Quick Share» y «Android» son marcas de Google LLC.

## Licencia

[MIT](LICENSE) © 2026 Pedro Reyes
