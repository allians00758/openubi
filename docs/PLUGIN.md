# openubi-cli в плагине Decky

`openubi-cli` это OpenUbi без окна: вход в аккаунт Ubisoft, список игр, загрузка и запуск. Один файл, x86_64, glibc 2.28 и новее.

## Быстрый старт

```bash
chmod +x /home/deck/Downloads/openubi-cli
/home/deck/Downloads/openubi-cli login --steam
/home/deck/Downloads/openubi-cli list
/home/deck/Downloads/openubi-cli install 273
/home/deck/Downloads/openubi-cli play 273 --fast
```

`273` здесь пример: `id` берётся из `list`.

В плагине положите файл в `bin/openubi-cli`, а `openubi.py` рядом с `main.py` или в `py_modules`. Запускайте от пользователя `deck`, без флага `root` в `plugin.json`: сессия и игры лежат в его домашней папке.

## Формат ответа

Добавьте `--json`. Строка, которая начинается с `{`, это событие. Остальные строки только для журнала, их пропускайте.

Последним приходит одно из двух:

```json
{"event":"done"}
{"event":"error","sign_in_needed":false,"message":"..."}
```

| Код выхода | Значение |
|---|---|
| 0 | успех |
| 3 | нужен вход (`sign_in_needed: true`) |
| 2 | неверные аргументы |
| 1 | другая ошибка |

## Авторизация

```bash
openubi-cli --json login --steam
```

1. Открывается страница входа Ubisoft в браузере Steam, в игровом режиме тоже. Нужен отладчик браузера Steam, он включён, пока установлен Decky Loader.
2. Пользователь входит сам, включая код 2FA. Плагин пароль не получает.
3. Команда сохраняет сессию, закрывает вкладку и завершается. Ожидание до 15 минут.

Дальше сессия продлевается сама. Если Ubisoft её отозвал, любая сетевая команда вернёт код 3: снова вызовите `login --steam`.

Другие способы: `login` без флага открывает установленный браузер (режим рабочего стола), `login --ticket` читает тикет `ubi_v1` со стандартного ввода. Выход: `logout`.

Проверить вход без сети:

```bash
openubi-cli --json status
```

```json
{"event":"status","version":"0.1.0","signed_in":true,"account":"DeckPlayer",
 "connect_installed":true,"connect_signed_in":true,
 "installs":[{"id":273,"name":"...","path":"/home/deck/Games/OpenUbi/...","complete":true}]}
```

**Сессию храните как пароль.** Она лежит в `~/.local/share/openubi/auth.toml` (права 0600). Не выводите этот файл в журнал и не отправляйте на сервер.

### Второй вход, в клиент Ubisoft

Игру запускает официальный Ubisoft Connect в Proton, у него свой вход. Он нужен один раз: при первом `play` клиент установится (около 260 МБ) и покажет своё окно, пользователь входит и отмечает «запомнить меня». Поле `connect_signed_in` говорит, что это уже сделано. Чтобы пройти этот шаг заранее, есть `connect signin`. Уже скачанный установщик подставляется так: `connect setup --installer /home/deck/Downloads/UbisoftConnectInstaller.exe`.

## Список игр аккаунта

```bash
openubi-cli --json list            # спросить Ubisoft
openubi-cli --json list --cached   # последний ответ, мгновенно и без сети
```

```json
{"event":"library","account":"DeckPlayer","games":[
  {"id":273,"name":"...","state":"installed","path":"/home/deck/Games/OpenUbi/...",
   "cover":"https://...","background":"https://...","logo":null}]}
```

| `state` | Что показать |
|---|---|
| `available` | «Установить» |
| `partial` | «Продолжить загрузку» |
| `installed` | «Играть» |
| `update` | «Обновить», запуск тоже возможен |
| `unavailable` | у Ubisoft нет сборки: копия из Steam или снята с продажи |

`cover`, `background`, `logo` и `path` могут быть `null`. При открытии плагина покажите `--cached`, затем обновите список обычным `list`.

## Загрузка

```bash
openubi-cli --json install 273
```

```json
{"event":"progress","done":4194304,"total":48000000000,"file":"data.forge"}
```

- **Конец:** последний `progress` может быть меньше `total`. Готово, когда пришло `done`.
- **Папка:** `~/Games/OpenUbi/<название>`; своя через `--path /run/media/deck/SD/Games/Name`.
- **Пауза:** пошлите процессу SIGTERM. Тот же `install` продолжит с места остановки.
- **Обновление:** тот же `install`. **Проверка и починка:** `install 273 --verify`.
- **Удаление:** `remove 273`. Сохранения и моды в папке игры остаются.

## Запуск из Steam со своего exe

Так сделано в SDH Game Data. Цель ярлыка это настоящий exe игры, Proton запускает Steam, а `openubi-cli` стоит в параметрах запуска:

```
'/путь/к/openubi-cli' steam 273 %command%
```

Что для ярлыка нужно, говорит `resolve`:

```bash
openubi-cli --json resolve 273
```

```json
{"event":"resolved","id":273,"name":"...","exe":"/home/deck/Games/OpenUbi/.../game.exe","start_dir":"/home/deck/Games/OpenUbi/..."}
```

Поставьте `exe` как Target, `start_dir` как Start In и выберите ярлыку Proton. Что делает `steam`:

1. При первом запуске ставит официальный клиент Ubisoft в общий префикс.
2. Прописывает там папку игры, как это сделал бы её установщик.
3. Запускает exe игры командой Steam, меняя только папку префикса. Игра сама находит клиент, как в Windows. `uplay://` не используется.
4. Следит за игрой. Если она поднимается через промежуточный лаунчер, это не считается выходом. Если exe завершился, а клиент так и не появился, просит клиент запустить игру.
5. После выхода вежливо закрывает клиент, иначе Steam показывал бы, что игра идёт.

**Официальный клиент остаётся в префиксе**: библиотеки игр Ubisoft проверяют лицензию через него. Собственный exe игры его не заменяет.

Итог последнего запуска лежит в `status` → `launch`: `id`, `phase` (`first_setup`, `starting`, `ended`), `at`, `error`.

Без Steam, например в режиме рабочего стола, есть `openubi-cli play 273 --fast`.

## Чтобы вход не слетал

- **Один префикс на все игры**, `~/.local/share/openubi/connect-prefix`. Не копируйте его для каждой игры: Ubisoft при каждом продлении меняет токен, и копии выбивают друг друга.
- **Сохранённый вход клиента** копируется после каждого нормального завершения. Если игру закрыли принудительно и файл входа пропал, он восстановится при следующем запуске.
- **Сессия аккаунта** продлевается сама. Вызывайте `openubi-cli --json keepalive` раз в несколько часов: он обновит её, если прошло больше 12 часов. Процессы продлевают её по очереди.
- **Данные вне папки плагина**, поэтому обновление плагина их не трогает.

Если пользователь сменил пароль или завершил все сеансы на сайте Ubisoft, войти придётся заново.

Используйте для всех игр Ubisoft одну версию Proton: префикс у них общий.

## Вход из интерфейса Steam

`login --steam --no-open` не открывает страницу сам, а сообщает её адрес:

```json
{"event":"open_url","url":"https://connect.ubisoft.com/login?..."}
```

Во frontend: `Navigation.NavigateToExternalWeb(url)`. Команда ждёт входа, сохраняет сессию и закрывает страницу.

## Backend плагина

```python
import os
import decky
from openubi import OpenUbi, SignInNeeded

class Plugin:
    async def _main(self):
        binary = os.path.join(decky.DECKY_PLUGIN_DIR, "bin", "openubi-cli")
        self.ubi = OpenUbi(binary, decky.DECKY_USER_HOME)

    async def status(self):
        return await self.ubi.status()

    async def login(self):
        return await self.ubi.login()

    async def games(self, cached=False):
        try:
            return {"games": await self.ubi.games(cached)}
        except SignInNeeded:
            return {"sign_in_needed": True}

    async def install(self, game_id):
        async def progress(event):
            await decky.emit("openubi_progress", game_id, event["done"], event["total"])
        return await self.ubi.install(game_id, progress)

    async def pause(self, game_id):
        self.ubi.pause(game_id)

    async def _unload(self):
        for game_id in list(self.ubi.downloads):
            self.ubi.pause(game_id)
```

Во frontend: `callable("games")` и `addEventListener("openubi_progress", ...)` из `@decky/api`.

## Где что лежит

| Путь | Содержимое |
|---|---|
| `~/.local/share/openubi/settings.json` | папка игр, Proton, язык игр, параметры запуска |
| `~/.local/share/openubi/connect-prefix` | префикс Proton с клиентом Ubisoft |
| `~/Games/OpenUbi` | игры |

`OPENUBI_DATA_DIR` задаёт другую папку данных. Настройки общие с оконной программой OpenUbi.

## Лицензия

GPL-3.0-or-later. Если плагин распространяется вместе с `openubi-cli`, приложите `LICENSE` и `NOTICE` и ссылку на исходный код: https://github.com/allians00758/openubi. `openubi.py` тоже под GPL.
