# Утечка pidfd в приложениях с мостом at-spi2-atk (2026-12-11)

Стенд `ssh beta@debian`: Debian 13, ядро 6.12.113, Cinnamon 6.4.10-2+deb13u1
(muffin 6.4.1-1) на Wayland, at-spi2-core / libatk-adaptor 2.56.2-1+deb13u2,
libdbus 1.16.2 (`libdbus-1.so.3.38.3`), GLib 2.84.4.

## Что видно

- У `cinnamon` росли fd до мягкого лимита 1024; после этого композитор не
  принимает клиентов, вызовы AT-SPI висят, сеанс падает вместе с Xwayland
  (`WL: file descriptor expected … error in client communication`).
- 90 % fd — `anon_inode:[pidfd]`; `Pid:` в `/proc/<pid>/fdinfo/<fd>` у всех,
  кроме одного (Xwayland), — `-1`: процессы давно завершились.
- Серии по 20–50 вызовов (`~/fdseries.sh` на стенде; счётчик до и после,
  простой между сериями — 0):

| Клиент | pidfd в cinnamon на вызов |
|---|---|
| `true`, `xdpyinfo`, `xmessage` (X через Xwayland) | 0 |
| GTK3-приложение под Wayland (`tests/apps/gtk3-sample.py`), запуск и kill | 0 |
| `hangui --version` | 0 |
| `hangui apps`, `hangui doctor` (до исправления) | **3** |
| клиент libatspi (`gi.repository.Atspi`, обход приложений) | **3** |
| `hangui apps`/`tree`/`doctor`/`inspect --at` ×50, `watch --hover` ×20, `launch` ×10 (после исправления) | **0** |

- `strace -f -k -p <cinnamon> -e trace=pidfd_open,getsockopt` на одном
  `hangui apps`: `getsockopt(SO_PEERPIDFD)` из libdbus, вызванный из цикла
  libatspi в главном цикле Cinnamon, — это приём входящего p2p-соединения
  на сокет моста `/run/user/1000/at-spi2-XXXXXX/socket`.

## Причина

1. **hangui:** `atspi` 0.30 подключает `atspi-connection` с фичами по умолчанию,
   и `p2p` включён, хотя в манифесте hangui он выключен.
   `AccessibilityConnection::new()` при старте (`Peers::initialize_peers`)
   открывает p2p-соединение с каждым приложением, у которого есть
   `GetApplicationBusAddress`, — по одному на процесс hangui.
   **Исправлено:** `vendor/atspi` (тот же 0.30.0, `atspi-connection` с
   `default-features = false`) через `[patch.crates-io]`.
2. **Чужая ошибка:** приложение с мостом at-spi2-atk (Cinnamon, любое
   GTK3-приложение) оставляет 3 pidfd на каждое принятое p2p-соединение
   навсегда. dbus-daemon 1.16.2 на той же libdbus мёртвых pidfd не держит
   (сессионная шина: 207 pidfd, 0 мёртвых), значит libdbus закрывает их при
   освобождении соединения, а мост своё соединение (или его транспорт с
   credentials) после отключения клиента не освобождает. Сокеты при этом
   закрываются (у Cinnamon их 31). Это гипотеза по поведению: исходники
   `atk-adaptor/bridge.c` (`new_connection_cb`) не сверены. До libdbus 1.15.x
   (без `SO_PEERPIDFD`) та же утечка была бы только памятью — поэтому её не
   замечали.

Известных issue в at-spi2-core, linuxmint/cinnamon и linuxmint/muffin поиск не
нашёл (2026-12-11).

## Воспроизведение без hangui

`docs/research/atspi-p2p-pidfd-repro.sh [N]` — запускает GTK3-приложение, берёт
его p2p-адрес (`GetApplicationBusAddress`) и подключает к нему N коротких
клиентов `gdbus call`. Результат на стенде:

```
10 clients: pidfd 0 -> 30, all fds 16 -> 46
dead pids behind the pidfds: 30
```

## Защита в hangui

- hangui не открывает p2p-соединений (п. 1).
- `doctor`: строка `compositor_fds` (contracts.md §5), `warning` от 80 % лимита.
- `scripts/e2e-a11y.sh`, `scripts/e2e-probe.sh`: не стартуют от 80 % лимита и
  падают, если прогон оставил в композиторе больше `HANGUI_E2E_FD_GROWTH` (5) fd
  (`scripts/compositor-fds.sh`).

## Черновик отчёта (не отправлен)

Куда: GNOME GitLab, `GNOME/at-spi2-core` (компонент atk-adaptor); копию —
`linuxmint/cinnamon` со ссылкой, так как там это валит сеанс.

> **atk-bridge: every peer-to-peer client leaves 3 pidfds in the application
> (libdbus ≥ 1.15, SO_PEERPIDFD)**
>
> at-spi2-core 2.56.2, libdbus 1.16.2, Linux 6.12, Debian 13.
>
> An application with the atk bridge accepts peer-to-peer connections on
> `$XDG_RUNTIME_DIR/at-spi2-XXXXXX/socket` (`GetApplicationBusAddress`). After
> a client connects, makes one call and exits, the application keeps three
> `anon_inode:[pidfd]` descriptors whose `Pid:` in fdinfo is `-1`. The socket
> itself is closed. dbus-daemon on the same libdbus does not keep pidfds of
> clients that disconnected, so the connection (and the credentials libdbus
> read with `SO_PEERPIDFD`) seems never to be freed by the bridge after the
> peer goes away.
>
> Every AT-SPI client that uses peer-to-peer connections (libatspi does; so
> does the Rust `atspi` crate with its default features) therefore adds 3 fds
> to every accessible application it touches. In a desktop shell that runs the
> bridge (Cinnamon 6.4 on Wayland) the count reaches the soft limit of 1024
> after a few hundred client runs; the compositor then stops accepting
> clients and the session goes down.
>
> Reproduction (GTK3 app, gdbus only): attached script — 10 clients:
> pidfd 0 → 30, all of them of exited processes.
>
> Expected: the bridge unrefs the peer connection when it is disconnected, so
> its pidfds are closed.
