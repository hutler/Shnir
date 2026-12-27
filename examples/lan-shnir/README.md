# Shnir для тестовой сети с PSina

Проверенная база Shnir be12eae2fc655d8e39cbfab9501d14f5c178cb72, бинарник 1.0.0-rc.2, схема 5 и каталог suite из той же ревизии. PSina ccb3e6372ab0e0a936139588649ee8385984e5bf с 046 и 047. Изменения 45b39e5 относятся к адаптеру PoTask. В Shnir не накладывать патчи. Штатный автономный бинарник сам по себе не предоставляет вход PSina. Для него нужен Node.js-хост suite/main.mjs из исходников. Лабораторные веб-хосты из tests/psina-linked.mjs в сети не запускать.

## Сборка и автономная проверка

Ubuntu 24.04 x64, непривилегированный пользователь, Node.js 24 с npm, Rust stable, build-essential, pkg-config, libssl-dev, CA и curl. Изолированные каталоги /opt/shnir и /opt/psina-client содержат закреплённые исходники. Скопируйте examples/lan-shnir из текущей версии в /opt/lan-shnir отдельно от базовой сборки. Если согласована новая проверенная ревизия Shnir, передайте её полный SHA через SHNIR_COMMIT. Для дополнительной сверки сохраните доверенный модуль общего профиля в /opt/lan/profile.mjs. При его отсутствии опустите последний аргумент offline.mjs. Библиотеки PSina нужны локально, доступ к БД издателя службе Shnir не нужен.

```sh
set -eu
umask 077
cd /opt/shnir
test "$(git rev-parse HEAD)" = "${SHNIR_COMMIT:-be12eae2fc655d8e39cbfab9501d14f5c178cb72}"
test "$(git -C /opt/psina-client rev-parse HEAD)" = ccb3e6372ab0e0a936139588649ee8385984e5bf
npm --prefix /opt/psina-client ci --ignore-scripts --no-audit --no-fund
npm --prefix web ci
npm --prefix web run build
cargo build --locked --release -p shnir
IP=192.168.56.10
node /opt/lan-shnir/profile.mjs "$IP"
SHNIR_MODE=release node /opt/lan-shnir/offline.mjs /opt/psina-client /opt/lan/profile.mjs
```

IP заменяется на конкретный частный IPv4 сервера. Генератор не занимается DNS. Отдельно запустите общую проверку серверного IP и DNS до старта служб и проверку DNS с отдельного клиента. Серверный TLS SAN shnir.studio.test, цепочка тестового CA на клиенте и на сервере. Публичный HTTPS Shnir только на IP:8447, внутренний API только 127.0.0.1:7445. Исходящие HTTPS PSina https://psina.studio.test:8443 и mTLS https://psina.studio.test:8444/adapter/shnir-tide. Последний порт закрыт для браузера. Установке выдать отдельный клиентский сертификат CA адаптеров.

## Одноразовый проект на стенде

Только в согласованном окне испытаний. Используйте пустые /var/lib/shnir и /run/shnir с правами 0700. Выделите для конфигурации отсутствующий путь /etc/shnir, подготовьте оператору право создать его. Убедитесь, что 7445 свободен. В первом терминале после сборки выполните команды ниже.

```sh
umask 077
cd /opt/shnir
target/release/shnir --data-dir /var/lib/shnir/data init
target/release/shnir --data-dir /var/lib/shnir/data serve --listen 127.0.0.1:7445
```

Во втором терминале создайте тестовый проект с единственным локальным человеком. Если нужен пример карточки, загрузите синтетическое событие штатным SDK с одноразовым ingest и сохраните ID проблемы. Указанная локальная роль нужна для собственной проверки Shnir. Она не предоставляет назначений PSina.

```sh
set -eu
umask 077
cd /opt/shnir
admin() {
  target/release/shnir --data-dir /var/lib/shnir/data --server https://127.0.0.1:7445 --json --token-file /var/lib/shnir/data/admin.token "$@"
}
admin projects create tide QA
admin token issue tide artist operator --out /run/shnir/operator
```

Остановите первый процесс штатным Ctrl+C. Подготовьте независимую проверку резервной копии и сверку бинарника.

```sh
target/release/shnir --data-dir /var/lib/shnir/data --json backup /var/lib/shnir/backup
target/release/shnir --data-dir /var/lib/shnir/data --json verify-backup /var/lib/shnir/backup
sha256sum target/release/shnir
```

## Регистрация и вход

Владелец PSina регистрирует отдельный web-клиент с точными URI https://shnir.studio.test:8447/callback и https://shnir.studio.test:8447/backchannel. Установка shnir-tide, продукт shnir, адаптер 1.0, контракт и возможности версии 1. Проект tide → tide. Объект project, object_id tide, операция detail.read, local_role detail.read. Разрешение только отдельному тестовому human, после подтверждения личности. Сводка требует независимого summary.read на объекте summary. В минимальном сценарии сводку, operator и raw.read в PSina не назначать.

Скопируйте fixture.json в закрытый /run/shnir/binding.json. Подставьте фактические client и installation трёх продуктов, положительный ID активного депо game, неизменяемый subject человека, SHA-256 бинарника и manifest_sha256 проверенной копии. Совпадение ID с примером не подтверждает регистрацию. Укажите верные соответствия lab → tide, source → game/main, diagnostics → tide. Пример рассчитан на общий проект tide, Lode 0.5.4 и Smelter 1.4.1. При другой схеме остановитесь и согласуйте профиль. Не помещайте секреты в binding.json.

```sh
node /opt/lan-shnir/profile.mjs "${IP:?set server IP}" /run/shnir/binding.json /etc/shnir
```

В /etc/shnir/trusted-ca.pem положите корень серверов. В /run/shnir нужны web.pem и web-key.pem для HTTPS, mtls.pem и mtls-key.pem для исходящего mTLS и oidc с секретом web-клиента. Права 0600. Не заменяйте ими сертификат внутреннего API. В /run/shnir/enrollment.json положите id и challenge из begin-link тестового пользователя. Перед каждой изменяющей операцией сверьте план и передайте его data.approval в течение пяти минут вместо APPROVAL. Не переносите значение между планами.

```sh
cd /opt/shnir
C=/etc/shnir/private.json
node suite/main.mjs doctor "$C"
node suite/main.mjs plan "$C" prove
node suite/main.mjs prove "$C" APPROVAL
# В PSina проверить report и согласие человека. Заменить challenge в enrollment на receipt_id UUID, сохранить id.
node suite/main.mjs plan "$C" activate
node suite/main.mjs activate "$C" APPROVAL
node suite/main.mjs plan "$C" inventory
node suite/main.mjs inventory "$C" APPROVAL
# В PSina подтвердить inventory_id и режим pilot только для artist.
node suite/main.mjs serve "$C"
```

На отдельном клиенте с доверенным CA проверьте `curl -fsS https://shnir.studio.test:8447/capabilities`, режим pilot и detail=true. Откройте /card/<ID проблемы> либо /card. При одном detail.read адрес / может быть недоступен. Карточка не раскрывает дампы, произвольные события, CSV или скриншоты. После отзыва обновление и повторное открытие должны отказать. При потере PSina не возвращайте кэш. Переходы к другим продуктам выключены. При выключении завершите serve штатно, не удаляйте adapter.sqlite, ключи или БД до окончания согласованной процедуры стенда.

Офлайн-прогон проверяет совпадение адресов с общим профилем, отказы неверным адресам, настоящие локальные init, создание проекта, резервирование, doctor и план prove. Он не подключается к LAN и не проверяет на ней DNS, доверие к CA, назначения и вход.
