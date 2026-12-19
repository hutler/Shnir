# Контракты Shnir v1

Это проект публичного контракта для T002 и T006. Разделы ниже задают минимальные поля, семантику повторов и границы доверия. До изменения v1 обновлять схемы, независимые эталоны и тест старого клиента. Примеры условны. [Контракт агента](AGENTS-AI.md) задаёт ограничения выдачи и полный реестр инструментов.

## 1. Общие правила

HTTPS, префикс `/api/v1`, Bearer только в заголовке. Клиент проверяет сертификат и имя хоста. Браузер обменивает ключ на короткую серверную сессию в Secure, HttpOnly, SameSite=Strict cookie. Для записи защищать сессию от CSRF, проверять Origin. Не хранить токены в URL, локальном хранилище браузера или истории команд. UE использует отдельный вход с идентификатором маршрута без полномочий чтения. MCP по сети расположен отдельно на `/mcp`.

JSON UTF-8. Время RFC 3339 UTC. ID — непрозрачные непустые ASCII-строки до 128 знаков из букв, цифр, точки, дефиса и подчёркивания. Для новых событий SDK генерирует случайный UUID. Сервер не выводит порядок из ID. SHA-256 в виде 64 строчных шестнадцатеричных цифр. Продолжительности в миллисекундах, размеры в байтах, счётчики неотрицательны. Неизвестные опциональные поля той же версии допускаются, не получают полномочий и отбрасываются перед сохранением. Отклонить дубли ключей, ошибочные типы, неизвестную обязательную семантику или major-версию.

В таблице P означает `/projects/{project_id}`. Чтение по ID проверяет принадлежность ресурса указанному проекту. Недоступный чужой ID возвращает такой же not_found, как отсутствующий.

| Операция HTTP | CLI после shnir --json | Право |
|---|---|---|
| GET /access, GET /capabilities, GET /projects | whoami, capabilities, projects list | Собственный контекст |
| POST /projects, POST P/credentials, DELETE P/credentials/{id} | projects create, token issue, token revoke | admin. Секрет только в защищённый файл |
| POST P/builds, POST P/builds/{id}/modules | builds register, symbols upload | publisher |
| POST P/channels | builds assign | publisher |
| POST P/imports/smelter | import smelter | publisher, проверенный локальный [экспорт](TIDE.md) |
| GET P/builds/{id}, GET P/events/{event}/stacktrace | builds show, stacktrace | read, в MCP get_build и get_stacktrace |
| POST P/events, PUT P/events/{event_id}/attachments/{file_id} | send, upload | ingest |
| POST P/sessions, POST P/intervals | sessions send, intervals send | ingest |
| GET P/issues, GET P/issues/{id}, GET P/events/{id} | issues list, issues show, events show | reader или agent.read, агент получает проекцию |
| PATCH P/issues/{id}, POST P/events/{id}/reprocess | issues update, events reprocess | operator |
| GET P/events/{id}/attachments/{file_id} | attachments download | отдельное raw.read и право чтения |
| GET P/builds/{id}, GET P/builds/compare, GET P/stats | builds show, builds compare, stats | reader или agent.read |
| POST P/operations/{name} | op NAME --input FILE | только объявленные операции, эффект и право из реестра |
| POST P/proposals/{id}/decision | proposals decide | operator, актуальная revision |
| GET /health/live, GET /health/ready | doctor | снаружи только признак готовности, детали по роли |

Списки принимают limit от 1 до 100 (50 по умолчанию), непрозрачный cursor, from и to. Для проблем порядок last_seen по убыванию, затем issue_id. Страница привязана к снимку, субъекту, фильтрам и проекту. На истечении — cursor_expired, не выдавать следующую произвольную страницу. Изменяемые объекты используют номер revision и If-Match. Записывающие операции без клиентского ID требуют Idempotency-Key в пространстве субъекта, проекта и операции.

## 2. Событие и вложения

```json
{
  "schema_version": 1,
  "event_id": "e_91",
  "occurred_at": "2026-12-19T10:15:00Z",
  "kind": "crash",
  "severity": "fatal",
  "environment": "qa",
  "build_id": "b_42_2",
  "session_id": "s_7",
  "exception": {"type": "EXCEPTION_ILLEGAL_INSTRUCTION", "module": "scene.exe"},
  "tags": {"scene": "harbour"},
  "breadcrumbs": [
    {"at": "2026-12-19T10:14:59Z", "category": "scene", "action": "enter"}
  ],
  "attachments": [
    {"file_id": "d_91", "kind": "minidump", "size": 1024, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}
  ]
}
```

Обязательны schema_version, event_id, occurred_at, kind, severity и environment. Для crash и error обязателен exception.type либо причина отсутствия. Виды — crash, error, warning, assert, ensure, hang, recovered, feedback и diagnostic. Критичность — info, warning, error, fatal. Источник доверия назначает сервер по ключу и проверенным данным, не по присланным тегам. Время приёма всегда отдельно. Время в будущем более чем на 5 минут маркировать clock_skew и не использовать для автоматической регрессии.

Предельный размер JSON события 256 КиБ. До 32 тегов по 64 символа ключ и 256 значение, до 128 breadcrumbs и 128 кадров. Поля исключения — тип, очищенное сообщение до 2 000 символов, модуль, кадры с относительными адресами или именами. Не принимать абсолютные пути в качестве команд чтения. Архивы и бинарные данные не кодировать в JSON. В примере хеш обозначает условный файл.

Первый успешный POST возвращает 202 после commit с полями `event_id, receipt_id, state, pending_files, request_id`. Повтор с идентичным нормализованным содержимым — 200 и исходный receipt_id с текущим состоянием. Конфликтующий повтор — 409 idempotency_conflict. Отпечаток вычислять по канонической записи принятых полей v1 с фиксированной политикой нормализации, без времени приёма и request_id. Хранить версию этой политики.

Каждый файл загружается отдельно как application/octet-stream с Content-Length по заранее объявленному file_id. Сверить длину и хеш. Первый успех — 201, повтор — 200. Неизвестный file_id не создаёт ссылок. Состояния файла — pending, available, missing, expired, rejected. Состояния обработки — queued, processing, complete, partial, failed, quarantine. Ожидание файла не удерживает worker. Через 15 минут неполное событие показать как partial. Поздняя корректная загрузка в срок хранения ставит повторный анализ.

## 3. Сборка и происхождение

```json
{
  "schema_version": 1,
  "build_id": "b_42_2",
  "release": "0.8.12",
  "platform": "windows-x64",
  "package": {"name": "scene.exe", "size": 4096, "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
  "ci": {"provider": "smelter", "instance": "studio", "project": "tide", "run_id": "run_42", "attempt_id": "a_2"},
  "sources": [
    {"kind": "git", "root": "code", "commit": "0123456789abcdef0123456789abcdef01234567"},
    {"kind": "lode", "root": "content", "instance": "studio-lode", "depot": "game", "revision": 18472}
  ],
  "modules": [{"name": "scene.exe", "pdb_guid": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", "pdb_age": 1}]
}
```

Минимум для регистрации — версия схемы, ID, release и platform. Отсутствие источников допустимо. Для verified_ci нужны доверенный импорт, пакет с проверенными размером и хешем, идентичность попытки и подтверждённое соответствие модулей. Публичный клиент с известным build_id остаётся недоверенным. Канал и линия выпуска регистрируются отдельно с историей. Преемственность устанавливает доверенный издатель явной связью predecessor_build_id либо проверяемым происхождением исходников. Запретить циклы и переход между проектами.

### Smelter

Опорная версия пилота 1.0.6. Адаптер читает подготовленный доверенным оператором каталог экспорта. Использовать опубликованные отчёты, артефакты и снимок плана. Не обращаться к внутренней БД. [Smelter game.jsonl v1](https://github.com/hutler/UmpaLumpaCDCI/blob/main/docs/game-reports.md) остаётся внешним форматом. Не добавлять в него частные поля.

| Из Smelter | В Shnir |
|---|---|
| Экземпляр, проект, run_id, attempt_id | Ключ конкретной попытки. Отдельные повторные запуски не склеиваются |
| build.package, размер из метаданных и build.sha256 | Идентичность пакета после проверки. Для архива хеш отдельного EXE не заменяет хеш архива |
| События scene, frame, result | Условия CI и отдельные измерения. timeout и failed не превращаются в crash |
| crash.dmp, размер и SHA-256 артефакта при crash | Отдельное вложение. Его отсутствие фиксируется, его хеш не используется как ID события |
| Фиксированный Git SHA, сервер и депо Lode с revision из плана | sources. Никогда не подставлять текущий HEAD или последнюю ревизию |
| Историческое назначение из Channels | Необязательная связь. Упавшая попытка может не попасть ни в один канал |

Для импорта одного отчёта сохранять ключ экземпляр + проект + запуск + попытка + путь отчёта + порядковый номер события. Повтор с другим содержимым возвращает конфликт. Сверять хеши до регистрации связей. Импортёр работает только с локальными путями оператора, привязанными к корню экспорта. Токены других продуктов не передавать на сервер. Ревизии Lode читать на стороне разрешённого клиента через [структурированный CLI](https://github.com/hutler/Lode/blob/main/lode/docs/CLI-JSON.md). При неполном наборе файлов явно вернуть список недостающих.

### Unreal Engine

По [руководству Epic](https://dev.epicgames.com/documentation/unreal-engine/crash-reporting-in-unreal-engine) определить DataRouterUrl при упаковке проекта. В T050 зафиксировать версию, реальный формат, лимиты и ожидаемый ответ клиента до разработки адаптера. Не предполагать, что UE отправляет JSON Shnir. Уникальность — экземпляр, проект и CrashGUID. Поля движка и клиентские game data недоверенны. Дополнительный модуль не должен отправлять второе событие по тому же падению.

## 4. Сессии, интервалы и ошибки

Сообщение сессии содержит schema_version, message_id, session_id, occurred_at, transition (start, clean или crash), build_id и environment. Необязательные channel_id и event_id связывают запуск с точным назначением и падением. Для интервалов передавать session_id, sequence, start, duration_ms, границы корзин и счётчики, пиковые ram_mib и vram_mib. Повтор sequence не дублирует измерения. Различать отсутствие поля и нулевое измерение. Строки ошибок, стек и произвольные метки не служат измерениями. Правила агрегирования заданы в [F07–F08](SPEC.md).

```json
{"schema_version":1,"error":{"code":"revision_conflict","retryable":false,"message":"Снимок устарел"},"request_id":"r_17"}
```

| HTTP | Примеры кодов | Действие |
|---|---|---|
| 400, 413, 422 | invalid_payload, too_large, unsupported_version, hash_mismatch | Исправить отправитель или входные данные |
| 401, 403, 404 | unauthenticated, permission_denied, not_found | Проверить полномочия без автоматического повышения |
| 409, 410 | revision_conflict, idempotency_conflict, cursor_expired | Сверить предмет операции или запросить свежий снимок |
| 429, 503, 507 | rate_limited, unavailable, storage_full | Повторить с исходным ID и задержкой, учитывать Retry-After |
| 200 с partial | symbols_missing, unsupported_platform, insufficient_evidence | Показать границы результата и допустимое продолжение |

CLI --json печатает один JSON-документ в stdout, прогресс в stderr. Коды выхода — 0 для принятого результата, в том числе partial, 2 для ошибки аргументов, 3 для доступа, 4 для отсутствия, 5 для конфликта, 6 для временной недоступности, 1 для иной ошибки. Проверять поле state отдельно от кода выхода. MCP возвращает structuredContent и соответствующее представление для старых клиентов, ошибки инструмента помечать isError со стабильным code. Ошибки транспорта отделять от ошибок предметной области.
