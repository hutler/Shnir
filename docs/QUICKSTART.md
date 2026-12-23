# Shnir на одной машине

Для версии 0.8.1 доступны [автоматическая установка](DEPLOY.md), [клиентские SDK](SDK.md), [проверка установки и профиля](AGENT-OPS.md) и [приём отчётов UE](UNREAL.md). Для проверки используйте отдельный каталог данных.

Сценарий применим к версии 0.8.1. См. также [расследование](INVESTIGATION.md) и [стабильность](RELEASES.md). Для новой установки начните с чистого каталога. При обновлении с 0.2–0.8.0 остановите сервер, сохраните копию каталога данных и запустите serve на прежнем каталоге. Версия 0.8.1 автоматически обновляет схему SQLite до v4. Для возврата на прежнюю версию потребуется копия до миграции. Установите Rust stable с поддержкой edition 2024, Node 24+ с npm, компилятор C и на Windows Visual Studio Build Tools с Windows SDK. Нужен локальный том для SQLite и запас свободного места более 2 ГиБ и 5% объёма. Примеры ниже для PowerShell 7 в корне проекта. Linux использует те же подкоманды бинарника без расширения .exe.

## Сборка и запуск

```powershell
npm --prefix web ci
npm --prefix web run check
npm --prefix web run build
cargo build --locked --workspace
$bin = "./target/debug/shnir.exe"
& $bin init
& $bin serve
```

Запуск без web/dist позволяет собирать серверные пакеты отдельно. Для UI сначала соберите web и повторите cargo build. После сборки для работы сервера Node не нужен. При первом запуске init создаёт .shnir в текущем каталоге. Сервер по умолчанию доступен только на 127.0.0.1:7444. Для другого порта используйте `serve --listen 127.0.0.1:7445` и глобальную опцию клиента `--server https://127.0.0.1:7445`. Для другой директории передавайте перед командой `--data-dir PATH`. Конфигурация пилота задаётся параметрами запуска. Завершение — Ctrl+C. Повторно init выполнять не нужно.

## Отправить событие

В другом терминале из того же каталога

```powershell
$bin = "./target/debug/shnir.exe"
$admin = @("--token-file", ".shnir/admin.token")
& $bin @admin projects create tide Tide
& $bin @admin token issue tide game ingest --out .shnir/game.token
& $bin @admin token issue tide tester operator --out .shnir/tester.token
& $bin @admin token issue tide assistant agent --owner tester --out .shnir/agent.token
& $bin --token-file .shnir/game.token send tide examples/event.json
& $bin --json --token-file .shnir/tester.token issues list tide
```

Приём асинхронный. После квитанции дождитесь обработки и повторите список. Вторичная отправка примера возвращает прежнюю квитанцию. Чтобы добавить второй случай, скопируйте пример и измените event_id. Для вложения объявите file_id, kind, size и sha256 в событии, затем вызовите `upload tide EVENT_ID FILE_ID LOCAL_PATH` с тем же ключом. У примера attachment.json хеш условный. Без права raw.read даже администратор не скачает файл. Добавляйте `--raw` только отдельному доверенному читателю или оператору.

Откройте https://127.0.0.1:7444/ после проверки отпечатка сертификата .shnir/cert.pem через доверенный локальный инструмент. Используйте ключ tester.token для работы с проблемами. Не отправляйте его в чат и не сохраняйте в URL. При обращении с другого доверенного компьютера передайте только сертификат и отдельный проектный ключ, укажите клиенту --ca и --token-file. Для сетевого размещения замените локальную пару сертификата и ключа на пару для фактического адреса. Не выставляйте экспериментальную установку в интернет.

## Агент

У агента отдельный ключ с владельцем, по умолчанию на 30 дней. Передайте MCP-клиенту исполняемый файл и абсолютные пути в аргументах. Для примера используется условный каталог установки

```json
{
  "mcpServers": {
    "shnir": {
      "command": "C:/Shnir/shnir.exe",
      "args": ["--server", "https://127.0.0.1:7444", "--ca", "C:/Shnir/.shnir/cert.pem", "--token-file", "C:/Shnir/.shnir/agent.token", "mcp"]
    }
  }
}
```

Пример для клиента с конфигурацией mcpServers. В Codex задать те же command и args в разделе mcp_servers.shnir. Значения токенов в конфигурацию не включать. Запросите whoami и capabilities. Затем list_projects, list_issues с project_id=tide, get_issue и get_context с полученным issue_id. Количество зарегистрированных операций и их точные аргументы см. в [реестре](../schemas/v1/operations.json). При truncated повторите с next_cursor в поле cursor и тем же фильтром. Аналог CLI

```powershell
$agent = @("--json", "--token-file", ".shnir/agent.token")
$feed = & $bin @agent issues list tide | ConvertFrom-Json
@{project_id="tide"; issue_id=$feed.items[0].issue_id} | ConvertTo-Json | Set-Content -Encoding utf8 .shnir/request.json
& $bin @agent op get_context --input .shnir/request.json
```

У клиента нет автоматического перехода на ключ администратора. По умолчанию MCP принимает только ключ агента. Отозвать его можно через `token revoke tide assistant` с административным ключом. Для смены ключа повторить token issue с тем же набором прав и владельцем, указав --rotate и новый защищённый выходной файл. Старая сессия становится недействительной.

## Наблюдение и ограничения

Для статистики используйте `stats tide`. Команда `cleanup` администратора только считает кандидатов, `cleanup --apply` удаляет просроченные данные. Сервер также выполняет очистку при запуске и раз в сутки. Срок получения сырого события 30 дней, квитанции 90, лога или дампа 14, снимка 7. Значения --max-events и --quota-mib ограничивают число активных событий и байты вложений на проект. При перегрузке учитывайте Retry-After.

Публичный ingest не доказывает происхождение релиза. Для проверенного импорта, публикации символов и расследования через MCP см. [пилот Tide](TIDE.md). Не передавайте секреты в именах, сообщениях, тегах и бинарных файлах. Текстовый фильтр не гарантирует удаление всех чувствительных сведений. Вложения хранятся без редактирования.

## Проверки

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
node tests/e2e.mjs
npm --prefix web run test:browser -- --fixture
pwsh -NoProfile -File tests/win64/probe.ps1
```

Последняя проверка только для Win64. Для браузерных тестов нужен Chrome или Edge, при необходимости задайте SHNIR_CHROME. Запускайте e2e после сборки статики и cargo build. Тест создаёт временную установку и два проекта, имитирует смену процесса сервера, сверяет HTTP, CLI и MCP, затем запускает браузер и отзывает тестовый ключ. Не назначайте переменные среды рабочего сервера тестовому процессу.
