# SPDX-License-Identifier: GPL-3.0-or-later
"""openubi-cli для плагина Decky: только стандартная библиотека, asyncio."""

import asyncio
import json
import os
import shlex
import signal


class SignInNeeded(Exception):
    """Нет входа в аккаунт Ubisoft, или он устарел."""


class OpenUbi:
    def __init__(self, binary, home="/home/deck"):
        self.binary = binary
        self.env = {**os.environ, "HOME": home}
        self.downloads = {}

    async def run(self, *args, on_event=None, on_start=None):
        """Выполняет команду и возвращает её последний ответ (dict)."""
        process = await asyncio.create_subprocess_exec(
            self.binary, "--json", *map(str, args),
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.DEVNULL,
            env=self.env,
            limit=16 * 1024 * 1024,  # библиотека приходит одной строкой
        )
        if on_start:
            on_start(process)
        answer, error = {}, None
        async for line in process.stdout:
            if not line.startswith(b"{"):
                continue  # строка для журнала
            event = json.loads(line)
            if event["event"] == "error":
                error = event
            elif event["event"] != "done":
                answer = event
                if on_event:
                    await on_event(event)
        code = await process.wait()
        if error:
            raise (SignInNeeded if error["sign_in_needed"] else RuntimeError)(error["message"])
        if code < 0:
            raise asyncio.CancelledError  # остановлено через pause()
        if code:
            raise RuntimeError(f"openubi-cli завершился с кодом {code}")
        return answer

    async def status(self):
        return await self.run("status")

    async def games(self, cached=False):
        return (await self.run("list", *(["--cached"] if cached else [])))["games"]

    async def login(self):
        """Открывает страницу Ubisoft в Steam и ждёт входа (до 15 минут)."""
        await self.run("login", "--steam")
        return await self.status()

    async def logout(self):
        await self.run("logout")

    async def install(self, game_id, on_progress=None, verify=False):
        """Скачивает, обновляет или докачивает. False, если поставлено на паузу."""
        try:
            await self.run(
                "install", game_id, *(["--verify"] if verify else []),
                on_event=on_progress,
                on_start=lambda process: self.downloads.__setitem__(game_id, process),
            )
            return True
        except asyncio.CancelledError:
            if asyncio.current_task().cancelling():
                raise
            return False
        finally:
            self.downloads.pop(game_id, None)

    def pause(self, game_id):
        process = self.downloads.get(game_id)
        if process and process.returncode is None:
            process.send_signal(signal.SIGTERM)

    async def keepalive(self):
        """Вызывать раз в несколько часов, чтобы сессия не истекла."""
        await self.run("keepalive")

    async def resolve(self, game_id):
        """exe, start_dir и options для ярлыка Steam на саму игру."""
        plan = await self.run("resolve", game_id)
        plan["options"] = f"{shlex.quote(self.binary)} steam {int(game_id)} %command%"
        return plan

    async def remove(self, game_id):
        await self.run("remove", game_id)
