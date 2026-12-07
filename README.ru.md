# S3 Browser

Браузер S3-совместимых хранилищ (MinIO, AWS S3 и любых совместимых) для
OpenIDEA. Открывается как панель инструментов (`location = "right"`) с деревом
«бакеты → папки → объекты» и кнопками для взаимодействия.

## Возможности

- **Список бакетов** — корневой запрос `GET /`.
- **Список объектов** — `ListObjectsV2` с `delimiter=/`, папки отображаются
  отдельными узлами, дерево раскрывается лениво.
- **Создание бакета** — кнопка «Create bucket» + ввод имени.
- **Загрузка** — выбрать локальный файл и загрузить в выбранный бакет/папку.
- **Скачивание** — текстовые объекты сохраняются в текущий открытый проект (с
  подтверждением при перезаписи), бинарные — в приватную директорию плагина. В
  уведомлении есть кнопка **Open folder** (macOS), открывающая папку сохранения
  в Finder.
- **Удаление** — объекта или бакета, только после подтверждения (`host::confirm`).

Все запросы подписываются **AWS Signature V4** (HMAC-SHA256), реализованным в
чистом Rust (`sha2` + `hmac`) — плагин самодостаточен и не требует внешних CLI.

## Сборка

```sh
rustup target add wasm32-wasip2
cargo test
cargo build --release --target wasm32-wasip2
cp target/wasm32-wasip2/release/depishev_openidea_s3_browser.wasm dist/plugin.wasm
```

SDK закреплён на OpenIDEA `v0.1.58` (plugin API 1.21).

## Установка для разработки

Плагин подключается ссылкой, а не из маркетплейса:

- `openidea-plugin link /path/to/openidea-s3-browser`, либо
- добавить папку в `links.json` в каталоге плагинов IDE:

```json
{ "paths": ["/Users/depishev/Documents/pet-projects/openidea-s3-browser/openidea-s3-browser"] }
```

Затем **Settings › Plugins › Reload** и одобрите запрошенные права.

## Упаковка

```sh
./pack.sh depishev.key
```

`pack.sh` собирает компонент, запускает `openidea-plugin check` и подписывает
`.oiplugin` (издатель `depishev`).

## Настройка

В **Settings › Plugins › S3 Browser**:

- **Endpoint** — базовый URL хранилища. По умолчанию `http://localhost:9000`
  (MinIO). Для AWS — `https://s3.amazonaws.com`.
- **Region** — регион для подписи. MinIO принимает любой (`us-east-1`).
- **Access key / Secret key** — учётные данные.
- **Session token** — опционально для временных учётных данных.
- **Timeout (ms)** — таймаут одного запроса (по умолчанию 30000).

> **Важно про секрет.** Поскольку AWS Signature V4 должен вычисляться внутри
> плагина, секретный ключ хранится в настройках IDE в открытом виде (не в
> системном keychain). Используйте ограниченные/выделенные учётные данные и,
> желательно, глобальные настройки, чтобы ключ не попал в git проекта.

Для локального теста поднимите silo (открытый форк MinIO):

```sh
docker run -d --name silo -p 9000:9000 -p 9001:9001 \
  -e MINIO_ROOT_USER=minioadmin \
  -e MINIO_ROOT_PASSWORD=change-me-long-password \
  -v "$PWD/data:/data" \
  docker.io/pgsty/silo:RELEASE.2026-11-12T00-00-00Z server /data --console-address ":9001"
```

и укажите `endpoint = http://localhost:9000`, `region = us-east-1`,
`accessKey = minioadmin`, `secretKey = change-me-long-password`.

Живые тесты подписи (запускаются при поднятом silo): `cargo test -- --ignored`.

## Права (capabilities)

- `storage`, `events` — обязательные (кэш настроек, реакция на их смену).
- `net:setting:endpoint` / `net.http:setting:endpoint` — хост из настройки
  `endpoint` (HTTPS / обычный HTTP), одобряется при применении.
- `net:localhost` — MinIO по умолчанию на loopback.
- `net:s3.amazonaws.com` — AWS по умолчанию.
- `fs.read:~` — чтение файла, выбранного для загрузки (под домашним каталогом).
- `project.read`, `project.write` — сохранение скачанных текстовых объектов в
  открытый проект.
- `process:uname`, `process:open` / `process:xdg-open` / `process:explorer` —
  кнопка «Open folder» в уведомлении (определяет ОС и открывает папку в
  Finder / файловом менеджере).

## Ограничения (v0.1.0)

- Адресация всегда path-style (подходит для MinIO; virtual-host пока нет).
- Без пагинации: максимум 1000 объектов на один уровень списка.
- Объекты скачиваются/загружаются целиком; лимит ответа хоста — 16 МиБ.
- Удаление бакета требует, чтобы он был пустым (как в S3).
