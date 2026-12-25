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

## Быстрый запуск

```bash
openubi-cli --json play 273 --fast
```

`--fast` пропускает запрос к серверам Ubisoft перед запуском. Лицензию всё равно проверяет сам клиент Ubisoft. Время старта клиента `--fast` не сокращает. Процесс живёт, пока идёт игра, и закрывает клиент после неё. Одновременно может идти одна игра.

**В игровом режиме запускайте через ярлык Steam, а не из backend плагина.** Иначе gamescope не покажет окно игры, а Steam не даст управление и оверлей. Ярлык создаётся один раз, во frontend плагина:

```ts
// cli: полный путь к bin/openubi-cli внутри папки плагина
async function addGame(cli: string, id: number, name: string): Promise<number> {
  const appId = await SteamClient.Apps.AddShortcut(name, cli, "", "");
  SteamClient.Apps.SetShortcutName(appId, name);
  SteamClient.Apps.SetShortcutExe(appId, `"${cli}"`);
  SteamClient.Apps.SetShortcutStartDir(appId, '"/home/deck"');
  SteamClient.Apps.SetAppLaunchOptions(appId, `play ${id} --fast`);
  return appId; // сохраните: по нему игра запускается дальше
}

function runGame(appId: number) {
  const gameId = ((BigInt(appId) << 32n) | 0x02000000n).toString();
  SteamClient.Apps.RunGame(gameId, "", -1, 100);
}
```

Совместимость (Proton) в свойствах ярлыка не включайте: `openubi-cli` это программа Linux, Proton она запускает сама. `SteamClient` это внутренний интерфейс Steam, Valve может его менять.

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

GPL-3.0-or-later. Если плагин распространяется вместе с `openubi-cli`, приложите `LICENSE` и `NOTICE` и ссылку на исходный код: https://github.com/allians00758/sdh-optiscaler-build/tree/openubi. `openubi.py` тоже под GPL.
