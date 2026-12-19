# Диагностика Tide в Shnir 0.4.0

В пилоте Smelter запускает готовый бинарник. Shnir читает локальный каталог одной попытки. Права на сервер Smelter, подключение к его БД и доступ к модели не нужны. Для разбора нужен Windows x64, сборка MSVC и работающая изоляция. На других хостах Shnir принимает события и файлы, для нативного разбора сообщает `unsupported_platform`.

## Что проверено

Использованы [Smelter 1.0.6](https://github.com/hutler/UmpaLumpaCDCI/tree/07dbdd9e70b7c878449f2b42f512ecac442b3bee), его сервер, агент, CLI и smelter-game. Исходник [examples/scene/main.cpp, строка 100](https://github.com/hutler/UmpaLumpaCDCI/blob/07dbdd9e70b7c878449f2b42f512ecac442b3bee/examples/scene/main.cpp#L100) вызывает RaiseException. Сборка Win64 RelWithDebInfo, MSVC 19.52.37032.0, Windows SDK 10.0.26100.0, /Zi /Od /DEBUG:FULL /INCREMENTAL:NO. Режим CPU, сцена Cove. Тест использует отдельные каталоги данных, временные ключи и локальные порты на машине разработки. Для CI предусмотрен отдельный Windows runner.

| Параметр контрольного прогона | Значение |
|---|---|
| scene.exe | 97 792 байта, SHA-256 `cbbed355f37fba28d708f6feff614249fc30b0c94fe81324a58d4dbff225e939` |
| scene.pdb | SHA-256 `e7a6a18854d83d8d578821acf4bf65e6b8c0bf614cbac9f3072b57fa9510cbee` |
| GUID и Age образа и PDB | `7229DC9E190B408DB0C728140946CD39-1` |
| Чужой PDB | `EADCB080DD8E490293DCCCFA8FCE5D1A-1` |
| Первое падение | run `85e08300-c231-4021-9d1a-1aa6db3c520a`, attempt `31435401-6cd6-42c4-a440-2f4a9420d863` |
| Первый crash.dmp | SHA-256 `73ae42cc334743422397dc8e1ca95f6f731a9641718752f3d8cc14a8def9c0d4` |
| Второе падение | run `946823a9-c0aa-4bbb-9eb5-022b025cec92`, attempt `a73b2f2d-28b2-419b-98b9-611f17982d0a` |
| Второй crash.dmp | SHA-256 `020973243c8da2a014623c276df3cf5f0b5aa0ea27ffff2af6af180ab39b899d` |
| Тайм-аут | run `f31a695a-f711-4b49-9549-f0686d798f50`, attempt `c73b33bd-98c9-4120-8f1b-18eeea0fe8fa` |

Оба дампа получены штатным режимом crash. Исключение `0xc000001d` (EXCEPTION_ILLEGAL_INSTRUCTION). До загрузки PDB первый кадр проекта имеет RVA `0x2510`, качество address и причину symbols_missing. Чужой PDB отклонён с HTTP 422 symbols_mismatch. После загрузки точной пары получен `scene.exe!main`, файл `main.cpp`, строка 100. У вызывающего кадра используется адрес возврата минус один байт. Качество line и статус complete относятся к первому кадру проекта. В контрольном прогоне видны пять кадров. Признак stack_complete=false сообщает, что конец стека не подтверждён.

После обработки первого дампа и повторного импорта в группе одно событие. После второго падения, двух повторных разборов и холодного старта две уникальные попытки в одной группе. Повтор возвращает прежний receipt_id. Изменённый файл при прежнем хеше отклонён. Тайм-аут создаёт отдельную запись diagnostic без исключения. Проверены CLI, MCP по stdio и Chrome при ширине 360 и 1200 px. Проверка двух вариантов оптимизации и ограничений процесса находится в [протоколе A3](WIN64-PROBE.md).

## Подготовка локального экспорта

Один каталог соответствует одной попытке. [Сокращённые примеры метаданных](../examples/smelter) показывают необходимые поля. Для запуска нужны исходные артефакты из той же попытки. Сохраните JSON без оболочки терминала в UTF-8. Используйте доверенный экземпляр Smelter и его обычные команды с флагом `--json`.

| Файл | Источник |
|---|---|
| report.json | smelter game RUN |
| artifacts.json | smelter artifacts RUN |
| plan.json | smelter details PIPELINE с полями plan и runs |
| game.jsonl | артефакт этого RUN |
| scene.exe | артефакт, указанный в build.package, с исходным именем и хешем |
| crash.dmp | артефакт при наличии dump в отчёте |
| channel.json | необязательный снимок назначения, только если подтверждены channel, run_id, attempt_id и sha256 пакета |

Каталог готовит доверенная сторона. SHA-256 сравнивается с экспортированными метаданными, подлинность самого экспорта обеспечивает издатель. Только простые имена файлов в корне. Символы доставляются отдельно. В 0.4 поддержан один главный PE как пакет. Для архива требуется отдельный манифест образов. План, строки команд и произвольное содержимое game.jsonl не загружаются на сервер. Из журнала извлекаются результат, сцена и идентичность пакета. Для внешней сборки с пустым plan.sources явно задаётся `--source-commit` от той же сборки. Аргумент не может заменить ревизию Git из плана. В пилоте Lode и назначение канала отсутствовали. Статус QA не выводится из ветки или последнего успешного запуска.

## Использование

Для созданного по [краткой инструкции](QUICKSTART.md) проекта tide выполните в PowerShell

```powershell
$bin = "./target/debug/shnir.exe"
& $bin --token-file .shnir/admin.token token issue tide ci publisher --out .shnir/ci.token
$publish = @("--token-file", ".shnir/ci.token")
$read = @("--token-file", ".shnir/tester.token")
$pin = "07dbdd9e70b7c878449f2b42f512ecac442b3bee"
$first = & $bin @publish --json import smelter tide ./target/tide/one --instance lab --source-commit $pin | ConvertFrom-Json
& $bin @read stacktrace tide $first.event_id
& $bin symbols inspect ./target/tide/scene.pdb
& $bin @publish symbols upload tide $first.build_id ./target/tide/scene.pdb
& $bin @read builds show tide $first.build_id
& $bin @read stacktrace tide $first.event_id
```

Разбор асинхронный. До готовности возможны pending и dump_pending. Публикация подходящего файла сама ставит затронутые события в очередь. Для ручного повтора оператор выполняет `events reprocess tide EVENT_ID`. Повтор той же команды импорта завершает недостающую передачу файла. Идентификатор сборки выводится из экземпляра, проекта CI (по умолчанию совпадает с проектом Shnir), запуска, попытки, game.jsonl и индекса отчёта. Выберите стабильный псевдоним экземпляра и при необходимости укажите `--ci-project`.

Ссылку на исходный отчёт включает оператор сервера через `SHNIR_SMELTER_INSTANCE=lab` и `SHNIR_SMELTER_HOST=ci.example.org`. Разрешены имя хоста и необязательный порт. Shnir формирует HTTPS-ссылку на API отчёта конкретного запуска без авторизационных данных. Для неё требуются отдельные права Smelter. Перенос канала через `builds assign tide BUILD_ID qa` добавляет запись истории. Исходный снимок CI остаётся неизменным.

При отдельной публикации сборки используйте `builds register tide manifest.json` по [схеме](../schemas/v1/build.json). Модуль содержит name, pdb_guid, pdb_age и SHA-256 образа. Публикуйте соответствующие EXE/DLL и PDB через `symbols upload`. Сверяются GUID и Age из файлов, для главного образа также SHA-256 пакета. Конфликт манифеста возвращает 409. Предел файла символов 4 ГиБ, рабочего набора до 64 файлов и 8 ГиБ. Действуют квота проекта и резерв места. Данные символов выдаются только как метаданные. Роль publisher не даёт прав чтения дампа.

## Контрольный сеанс агента

Используйте [настройку stdio](QUICKSTART.md). Передайте агенту только ключ agent и сертификат. Стартовый запрос для Codex

> В проекте tide найди последнюю группу падений. Верни issue_id, event_id, запуск и попытку, SHA-256 пакета, закреплённые ревизии, первый кадр проекта с качеством и недостающие доказательства. Ссылайся на факты get_context. Не запрашивай дампы или ключи. Если данных нет, укажи причину.

Детерминированный клиент в [tests/pilot.mjs](../tests/pilot.mjs) использует только structuredContent. Он вызывает list_issues → get_issue → get_context → get_stacktrace по event_id → get_build по build_id. Проверяет изменение snapshot_id после загрузки PDB. Отдельно сверяет результат с CLI и UI. На стенде ссылка на запуск проверена по структуре URL разрешённого тестового хоста. Сетевая доставка на внешний сервер в этот сценарий не входит.

## Повторить проверку

Соберите Shnir по QUICKSTART. В чистом рабочем каталоге из корня Shnir выполните следующие команды, указав путь к локальному репозиторию Smelter. Для CMake вне PATH передайте абсолютное имя программы в переменной CMAKE.

```powershell
$pin = "07dbdd9e70b7c878449f2b42f512ecac442b3bee"
New-Item -ItemType Directory target/pilot
git -C ../smelt archive --format=tar --output="$PWD/target/pilot.tar" $pin
tar -xf target/pilot.tar -C target/pilot
npm --prefix target/pilot/web ci
npm --prefix target/pilot/web run build
cargo build --locked --workspace --manifest-path target/pilot/Cargo.toml
node tests/tide.mjs
node tests/pilot.mjs
```

Значения GUID, SHA-256, run_id и attempt_id меняются при повторной сборке. Артефакты и временные базы для тестов находятся в target и не публикуются. После проверки их можно убрать командой `cargo clean` для этой рабочей копии.
