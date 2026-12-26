# Работа с OpenUbi

## Установка

Готовые файлы: [Releases](https://github.com/allians00758/openubi/releases), а до первого релиза вкладка [Actions](https://github.com/allians00758/openubi/actions), последняя успешная сборка, артефакт `openubi` (нужен вход в GitHub).

| Файл | Для чего |
|---|---|
| `OpenUbi-x86_64.AppImage` | программа с окном, без установки |
| `openubi-x86_64.tar.gz` | то же с `install.sh`: ставит в `~/.local/bin` и меню приложений |
| `openubi-cli-x86_64.tar.gz` | только командная строка, [для плагинов](PLUGIN.md) |

AppImage:

```bash
chmod +x /home/deck/Downloads/OpenUbi-x86_64.AppImage
/home/deck/Downloads/OpenUbi-x86_64.AppImage
```

Архив:

```bash
tar -xzf /home/deck/Downloads/openubi-x86_64.tar.gz -C /home/deck/Downloads
/home/deck/Downloads/openubi/install.sh
```

Ниже в командах `openubi`: это `~/.local/bin/openubi`. Подойдёт и сам AppImage, он принимает те же команды.

## Вход

Входов два, каждый нужен один раз.

1. **В OpenUbi**, для списка игр и загрузки. «Войти через Steam» работает и в игровом режиме, Steam должен быть запущен с Decky Loader. «Войти через браузер» открывает отдельный чистый профиль Chrome, Chromium, Brave, Edge, Vivaldi или Firefox, который потом удаляется. Пароль вводится только на странице Ubisoft.
2. **В Ubisoft Connect**, для запуска игр. Клиент устанавливается при первом запуске игры и показывает своё окно. Отметьте «запомнить меня».

Пока входа в OpenUbi нет, программа показывает только экран входа: ни библиотеки, ни настроек. Он же открывается, если Ubisoft завершил сессию. Без интернета, но с действующим входом, видна последняя загруженная библиотека.

**Выход:** «Настройки → Выйти». Загрузки встают на паузу, список игр удаляется с компьютера. Сами игры и вход в Ubisoft Connect остаются, ярлыки Steam продолжают работать.

Если установщик клиента уже скачан: «Настройки → Установить из файла…» или

```bash
openubi connect setup --installer /home/deck/Downloads/UbisoftConnectInstaller.exe
```

## Игры

- **Установить** ставит игру в очередь. Загружается одна, остальные ждут.
- **Пауза** останавливает загрузку. Продолжается она с места остановки, в том числе внутри большого файла и после перезапуска программы.
- **Обновить** появляется, когда у Ubisoft есть новая версия. Скачиваются только изменённые файлы, но каждый целиком.
- **Проверить файлы** сверяет хеши и заново скачивает повреждённое.
- **Удалить игру** удаляет файлы из списка Ubisoft. Сохранения и моды в папке игры остаются.
- **Добавить в Steam** создаёт ярлык. Для игрового режима запускайте игру через него. Proton в свойствах ярлыка не включайте.
- **Уже установленная игра:** «Настройки → Указать папку…». В ней должен быть `uplay_install.state`, его создают Ubisoft Connect, Optima и OpenUbi.

Копии, привязанные из Steam или Epic, могут не иметь сборки у Ubisoft: они находятся поиском с пометкой «Недоступна».

## Параметры запуска

Как в Steam: до `%command%` переменные и обёртки, после него параметры игры.

```
MANGOHUD=1 gamemoderun %command% -skipintro
```

Параметры после `%command%` передаются клиенту Ubisoft вместе с командой запуска; дойдут ли они до игры, решает он.

## Proton

По умолчанию берётся установленная GE-Proton (сначала GE-Proton11-19, иначе самая новая). Если её нет, umu скачает последнюю. Выбор общий для всех игр, потому что префикс у клиента Ubisoft один.

## Командная строка

```bash
openubi login --steam
openubi status
openubi list
openubi install 273
openubi install 273 --path /run/media/deck/SD/Games/Game
openubi install 273 --verify
openubi play 273
openubi play 273 --fast
openubi steam 273 %command%     # только в параметрах запуска Steam
openubi settings 273
openubi remove 273
openubi locate 273 /home/deck/Games/Game
openubi connect status
openubi logout
```

`273` это пример, `id` показывает `openubi list`. Подробности: `openubi --help`.

## Где что лежит

| Путь | Содержимое |
|---|---|
| `~/.local/share/openubi/auth.toml`, `demux.toml` | сессия. Храните как пароль |
| `~/.local/share/openubi/settings.json` | настройки |
| `~/.local/share/openubi/installs.json` | список установленных игр |
| `~/.local/share/openubi/connect-prefix` | префикс Proton с клиентом Ubisoft |
| `~/.local/share/openubi/logs` | журналы окна |
| `~/.cache/openubi` | обложки |
| `~/Games/OpenUbi` | игры |

## Если что-то не работает

| Что видно | Что делать |
|---|---|
| Нет кнопки «Войти через Steam» | Запустите Steam, проверьте, что работает Decky Loader, откройте экран входа заново |
| Вход в браузере не проходит проверку | Попробуйте вход через Steam или другой браузер |
| «Нужен вход» после долгого перерыва | Ubisoft отозвал сессию, войдите снова |
| Игра не стартует, открыт Ubisoft Connect | Посмотрите его окно: он может просить вход, принять соглашение или обновиться |
| `a game or Ubisoft Connect is already running` | Закройте игру или окно клиента |
| `not enough free space` | Освободите место или поставьте игру на другой диск через `--path` |
| Клиент Ubisoft сломан | Закройте OpenUbi и переустановите клиент, команда ниже. Сохранения, которые игра держит в префиксе, пропадут, если их нет в облаке Ubisoft |

Переустановка клиента: старый префикс не удаляется, а переименовывается.

```bash
mv /home/deck/.local/share/openubi/connect-prefix /home/deck/.local/share/openubi/connect-prefix.old
openubi connect setup
```

Для сообщения об ошибке приложите журнал:

```bash
tail -n 50 /home/deck/.local/share/openubi/logs/*.log
```
