# DeepTray — трей-хост и watchdog для DeepSeek Harness (dsh web)

Rust/Tauri 2 rewrite классического PowerShell-трея `dsh-tray.ps1`.

Безоконное приложение (`windows: []`) — живёт только в системном трее, следит за
`dsh web` на `127.0.0.1:3080` и перезапускает его при падении. Одновременно
получает статусы агентов DSH через локальный WebSocket-подобный RPC API и
показывает их в трей-меню.

## Возможности

| Возможность | Статус |
|---|---|
| Трей-иконка + меню (статус веб-сервера, агенты, dashboard, restart/stop, лог, выход) | ✅ |
| Watchdog: TCP-проба здоровья, автоперезапуск `dsh web`, grace-период, backoff 5–30 с, кап рестартов | ✅ |
| Монитор агентов через RPC API порта 3080 (`session.list` / `subagent.list`) | ✅ |
| Звук при завершении работы агента (современный системный звук или свой WAV) | ✅ |
| Чекбокс «Звук при завершении» в трей-меню (персист в `dsh-tray.json`) | ✅ |
| Single-instance (второй запуск сам завершается) | ✅ |
| Конфиг `dsh-tray.json` (порт, интервалы, баллуны, тема) | ✅ |
| Автозапуск при входе в Windows (`.lnk` в папке Startup) | ✅ |
| Тема меню: auto / light / dark (сохраняется в конфиг) | ✅ |
| Проверка обновлений (semver, prerelease < stable) | ✅ |
| Установка обновления `npm install -g @deepseek-ai/dsh@latest` | ✅ |
| Лог в `logs/deeptray.log` | ✅ |

## Сборка и запуск

Требуется Rust и Node.js. Все команды внутри `src-tauri/`:

```powershell
cd src-tauri
cargo test        # 168 unit-теста, 0 warnings
cargo build       # dev-сборка
cargo run         # запуск из консоли (лог в stdout + файл)
```

Тесты TS/JS (vitest, из корня проекта):

```powershell
npm test          # все тесты (tools/*.mjs, main.ts, vite.config.ts)
npm run coverage  # + отчёт покрытия v8
```

Скомпилированный бинарь: `src-tauri\target\debug\dsh-tray.exe`
(имя крейта в Cargo.toml не менялось). Релизная сборка через Tauri CLI
даёт бинарник с именем продукта: `npm run tauri:build` →
`target\release\DeepTray.exe` (+ NSIS-инсталлятор `DeepTray_2.0.0_x64-setup.exe`).

### Live-смоук

```powershell
$env:DSH_TRAY_HOME = "C:\path\to\dsh-tray-t"
Start-Process .\src-tauri\target\debug\dsh-tray.exe
# и смотреть logs\deeptray.log — строка "health: healthy" каждые healthintervalseconds
```

Чтобы процесс запускался с иконкой в трее без консоли — стандартная установка через
`cargo tauri build` (NSIS-инсталлятор, `bundle.targets = ["nsis"]`).

## Конфиг `dsh-tray.json`

Файл ищется в корне проекта (или в каталоге, переданном через `$env:DSH_TRAY_HOME`).
Ключи:

```jsonc
{
  "port": 3080,                        // порт dsh web
  "startscript": "start-dsh.cmd",      // скрипт запуска (получает порт как %1)
  "dshlogfile": "logs\\dsh-web.log",   // лог дочернего процесса
  "healthintervalseconds": 10,         // период пробы здоровья
  "startupgraceseconds": 120,          // время на старт после запуска
  "restartdelayseconds": 5,            // пауза перед рестартом
  "maxconsecutiverestarts": 10,        // лимит рестартов, потом пауза с backoff
  "healthconfirmations": 2,            // сколько подряд успешных проб = healthy
  "healthdebounceseconds": 20,         // окно дебаунса после healthy
  "language": "auto",                  // auto | en | ru
  "notifications": true,               // баллуны Windows
  "whaleicon": true,                   // иконка «кит» вместо стандартной
  "agentmonitor": true,                // включить мониторинг агентов
  "agentpollseconds": 5,               // период опроса агентов
  "agentnotifications": true,          // баллуны при смене статуса агента
  "badgeicon": true,                   // бейдж с числом активных агентов
  "toastson": true, "toastmax": 4, ... // настройка тостов
  "menutheme": "auto",                 // auto | light | dark
  "uizoom": 1.0,                       // масштаб панели (0.25–5.0); меняется подменю «Масштаб» и Ctrl+колесо
  "updatecheck": true,                 // проверять обновления при старте
  "updateintervalhours": 24,           // период проверки
  "updateapply": true,                 // показывать пункт «Update now»
  "soundonfinished": true,             // звук, когда агент закончил ход (Waiting) или завершён (Finished)
  "soundfile": "",                     // свой .wav вместо системного; пусто = системный звук
}
```

Ключи, которых нет в файле, берутся из значений по умолчанию (см. `config.rs`).

## Архитектура

`src-tauri/src/`:

- `main.rs` / `lib.rs` — точка входа, AppState, запуск потоков.
- `config.rs` — загрузка/валидация конфига.
- `process.rs` — запуск `start-dsh.cmd`, зомби-процесс.
- `health.rs` — TCP-проба порта (без HTTP: `TcpStream::connect_timeout`).
- `watchdog.rs` — run_loop: проба → рестарт → backoff. (16 unit-тестов)
- `agent.rs` / `apiproxy.rs` — RPC-клиент к `POST /api/<method>` на 3080.
- `status.rs` — агрегация статуса сервера/агентов, кэш.
- `tray.rs` — меню, hotkeys, обработчики, `spawn_refresher`.
- `notifications.rs` / `icons.rs` — баллыны Windows, иконки (вшиты в бинарь).
- `settings.rs` — Theme, Autostart (WScript COM → `.lnk` в Startup), persist.
- `update.rs` — semver-сравнение + `npm view`/`dsh --version` + `npm install -g`.
- `i18n.rs` — тексты меню/баллнов en/ru.

### Семантика обновлений

Сравнение версий строго по semver: prerelease того же самого ядра **не является**
обновлением для установленного стабила (stable 2.0.0 > 2.0.0-rc.1). Обновление = детач
`npm install -g @deepseek-ai/dsh@latest`, процесс продолжает работать, рестарт —
через пункт «Update & Restart».

## Расположение и принадлежности

Локальный standalone-проект (отдельный от других dev-проектов).
Никаких ключей/токенов не требует: только права на локальный порт 3080 и
(NPM) сеть для проверки обновлений.