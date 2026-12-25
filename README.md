# OpenUbi

Неофициальный нативный клиент Ubisoft Connect для Linux и Steam Deck: библиотека, загрузка, обновление и запуск ваших игр. Написан на Rust, основан на [Optima](https://github.com/Starkka15/Optima) и [openbnet](https://github.com/GloriousEggroll/openbnet).

*An unofficial native Ubisoft Connect launcher for Linux. The interface is in Russian and English.*

## Что умеет

- Вход на настоящей странице Ubisoft: через Steam (работает и в игровом режиме, нужен Decky Loader) или через Chrome, Chromium, Brave, Edge, Vivaldi, Firefox, в том числе из Flatpak.
- Библиотека игр аккаунта с обложками, поиском и избранным.
- Загрузка с серверов Ubisoft: очередь, пауза, продолжение с места остановки внутри файла, проверка хешей, обновления, починка файлов.
- Запуск через umu/Proton с параметрами запуска, как в Steam.
- Добавление игр в Steam и меню приложений.

## Как запускаются игры

Нативна вся работа до запуска. Саму игру стартует **официальный клиент Ubisoft Connect** в Proton: он проверяет лицензию и DRM. OpenUbi сам ставит его при первом запуске (`~/.local/share/openubi/connect-prefix`), в нём нужно один раз войти с отметкой «запомнить меня», а после игры он закрывается. Защита игр не обходится; без лицензии игра не скачается и не запустится.

## Установка

AppImage: скачать, сделать исполняемым, запустить. Либо архив `openubi-x86_64.tar.gz` и `install.sh` из него (ставит в `~/.local/bin`, root не нужен).

## Командная строка

    openubi login --steam        # вход через Steam; без --steam через браузер
    openubi list                 # игры аккаунта
    openubi install <id>         # скачать, обновить; --verify проверить файлы
    openubi play <id>
    openubi remove <id>
    openubi connect setup --installer UbisoftConnectInstaller.exe
    openubi connect status

### Для плагинов: `openubi-cli`

Та же командная строка без окна, с выводом в JSON. Описание и готовый модуль для Decky: [docs/PLUGIN.md](docs/PLUGIN.md).

Журналы: `~/.local/share/openubi/logs`.

## Сборка

Нужны Rust 1.95+ и `protoc`.

    cargo build --release -p openubi
    cargo test --workspace
    cargo test -p openubi-engine --features fake-server --test end_to_end

Последняя команда прогоняет вход, загрузку, обновление и удаление на поддельном сервере.

## Важно

Условия Ubisoft не предусматривают сторонних клиентов, вы используете программу на свой риск. Проект не связан с Ubisoft. Лицензия GPL-3.0-or-later, источники перечислены в [NOTICE](NOTICE).
