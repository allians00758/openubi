# Сборка

Нужны Rust 1.95 или новее, компилятор C и `protoc`. Библиотеки GTK, WebKit и Vulkan для сборки не нужны.

## На Steam Deck, в distrobox

Система Steam Deck доступна только для чтения, поэтому собираем в контейнере. Создать его, один раз:

```bash
distrobox create --yes --name openubi-build --image docker.io/library/ubuntu:22.04
```

Войти:

```bash
distrobox enter openubi-build
```

Поставить инструменты, один раз:

```bash
sudo apt-get update
sudo apt-get install -y build-essential curl git file protobuf-compiler python3-pip
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
. "$HOME/.cargo/env"
pip install --user ziglang cargo-zigbuild
```

Скачать код и собрать всё:

```bash
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
git clone https://github.com/allians00758/openubi.git "$HOME/openubi"
cd "$HOME/openubi"
curl -fsSLo /tmp/appimagetool https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
chmod +x /tmp/appimagetool
APPIMAGETOOL=/tmp/appimagetool packaging/build.sh
ls -lh dist
```

Обновить код и пересобрать, уже внутри контейнера:

```bash
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
cd "$HOME/openubi"
git pull --ff-only
APPIMAGETOOL=/tmp/appimagetool packaging/build.sh
```

Если контейнер перезапускался и `/tmp/appimagetool` пропал, скачайте его снова той же командой.

## Arch и CachyOS

```bash
sudo pacman -S --needed base-devel git rust protobuf
git clone https://github.com/allians00758/openubi.git
cd openubi
cargo build --release -p openubi -p openubi-cli
./target/release/openubi
```

## Что получается в `dist`

| Файл | Что это |
|---|---|
| `OpenUbi-x86_64.AppImage` | программа с окном (если задан `APPIMAGETOOL`) |
| `openubi-x86_64.tar.gz` | программа с окном и `install.sh` |
| `openubi-cli` | командная строка, от glibc 2.28 |
| `openubi-cli-x86_64.tar.gz` | она же с `PLUGIN.md` и `openubi.py` |
| `SHA256SUMS` | контрольные суммы |

Программа с окном требует glibc не старше той системы, где собрана, поэтому CI собирает её на Ubuntu 22.04 (glibc 2.35). `openubi-cli` собирается через `cargo zigbuild` с явной версией glibc.

## Тесты

```bash
cargo test --workspace
cargo test -p openubi-engine --features fake-server --test end_to_end
```

Вторая команда проходит вход, продление сессии, загрузку, продолжение, починку, обновление и удаление на поддельном сервере.

Нарисовать все страницы в PNG:

```bash
mkdir -p /tmp/snap
OPENUBI_SNAPSHOT_DIR=/tmp/snap cargo test -p openubi every_page
```

Уже лежащие там картинки сравниваются с новыми, поэтому для свежих возьмите пустую папку.

Проверить чтение входа настоящим браузером:

```bash
OPENUBI_BROWSER=/usr/bin/google-chrome cargo test -p openubi-weblogin -- --ignored
```

Посмотреть программу без аккаунта Ubisoft, с придуманными играми. В первом терминале:

```bash
cargo run -p openubi-engine --features fake-server --example fake_server
```

Сервер напечатает строку `OPENUBI_FAKE_HTTP=... OPENUBI_FAKE_DEMUX=...`. Во втором терминале вставьте её в начало обеих команд:

```bash
echo "ubi_v1 t=session-ticket-session-ticket-session-ticket" | OPENUBI_FAKE_HTTP=... OPENUBI_FAKE_DEMUX=... OPENUBI_DATA_DIR=/tmp/openubi-test cargo run -p openubi --features fake-server -- login --ticket
OPENUBI_FAKE_HTTP=... OPENUBI_FAKE_DEMUX=... OPENUBI_DATA_DIR=/tmp/openubi-test cargo run -p openubi --features fake-server
```

Возможность `fake-server` отключает TLS. В релизы её не включать.

## CI и релиз

`.github/workflows/build.yml` на каждый push в `main` запускает тесты и собирает файлы в артефакт `openubi`. Тег `v*` дополнительно создаёт релиз с этими файлами.

Выпустить версию: поменяйте `version` в корневом `Cargo.toml`, затем

```bash
cargo check --workspace
git add Cargo.toml Cargo.lock
git commit -m "OpenUbi 0.2.0"
git tag v0.2.0
git push origin main v0.2.0
```
