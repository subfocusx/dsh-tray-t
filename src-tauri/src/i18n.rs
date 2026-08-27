use std::collections::HashMap;

/// Minimal i18n layer.
///
/// The original hardcoded translations inside `Init-I18n`. Here all strings
/// live in plain arrays keyed by a stable identifier; adding another language
/// is just another array, no function changes.
pub struct I18n {
  pub code: &'static str,
  strings: HashMap<&'static str, &'static str>,
}

const EN: &[(&str, &str)] = &[
  ("status_healthy", "Healthy (:PORT)"),
  ("status_warming", "Warming up (Ns grace)"),
  ("status_unhealthy", "Unhealthy (n/3)"),
  ("status_starting", "Starting..."),
  ("status_start_failed", "Start failed; retry pending"),
  ("status_script_missing", "Start script missing"),
  ("status_restart_pending", "Restart pending"),
  ("status_stopped", "Stopped"),
  ("status_needs_intervention", "Needs intervention"),
  ("menu_dashboard", "Open Dashboard"),
  ("menu_new_chat", "New Conversation"),
  ("menu_agents", "Agents"),
  ("menu_agents_none", "(no running agents)"),
  ("menu_agents_waiting", "waiting for input"),
  ("menu_agent_refresh", "Refresh"),
  ("menu_agent_show_log", "Show log"),
  ("menu_agent_stop", "Stop agent"),
  ("agent_status_row", "Running agents: N  (waiting: M)"),
  ("menu_autostart", "Start with Windows"),
  ("menu_sound", "Sound on finish"),
  ("menu_sound_test", "Test sound"),
  ("menu_theme", "Theme"),
  ("menu_theme_auto", "Auto"),
  ("menu_theme_light", "Light"),
  ("menu_theme_dark", "Dark"),
  ("menu_zoom", "Zoom"),
  ("menu_zoom_level", "Zoom: {0}%"),
  ("menu_zoom_in", "Zoom In"),
  ("menu_zoom_out", "Zoom Out"),
  ("menu_zoom_reset", "Reset to 100%"),
  ("menu_notifications", "Notifications"),
  ("menu_notifications_none", "(no notifications yet)"),
  ("menu_notifications_clear", "Clear notifications"),
  ("menu_restart", "Restart dsh"),
  ("menu_stop", "Stop dsh"),
  ("menu_exit", "Exit"),
  ("menu_copy_log", "Copy Recent Log"),
  ("menu_check_updates", "Check for Updates"),
  ("menu_update_now", "Update to v{0}"),
  ("menu_update_restart", "Update & Restart"),
  ("balloon_started", "dsh server started"),
  ("balloon_started_hint", "Server is running on http://127.0.0.1:{0}/"),
  ("balloon_recovered", "dsh server recovered"),
  ("balloon_recovered_hint", "Server is healthy again on http://127.0.0.1:{0}/"),
  ("balloon_unhealthy", "dsh server not responding"),
  ("balloon_unhealthy_hint", "Server on port {0} is not responding (check {1}/3)"),
  ("balloon_crash", "dsh server keeps crashing"),
  ("balloon_crash_hint", "Server crashed {0} time{2} in a row; auto-restart stops. Restart dsh manually."),
  ("balloon_stopped", "dsh server stopped"),
  ("balloon_stopped_hint", "Server on port {0} has stopped."),
  ("balloon_restarting", "Restarting dsh server…"),
  ("balloon_restarting_hint", "Server is restarting and will return on http://127.0.0.1:{0}/"),
  (
    "balloon_restart_cap_exceeded",
    "dsh keeps crashing; auto-restart stopped. Restart manually.",
  ),
  ("balloon_intervention_hint", "Auto-restart broken after repeated crashes. Restart dsh manually."),
  ("balloon_error", "error"),
  ("balloon_agent_start", "agent started"),
  ("balloon_agent_start_hint", "{0} started running"),
  ("balloon_agent_waiting", "agent waiting"),
  ("balloon_agent_waiting_hint", "{0} is waiting for your input"),
  ("balloon_agent_finish", "agent finished"),
  ("balloon_agent_finish_hint", "{0} finished"),
  ("balloon_agent_stopped", "agent stopped"),
  ("balloon_agent_stopped_hint", "{0} stopped"),
  ("balloon_agent_log", "agent log"),
  ("balloon_copied", "log copied"),
  ("balloon_copied_hint", "Recent dsh log copied to clipboard."),
  ("balloon_theme_applied", "theme: {0}"),
  ("balloon_update_available", "New version {0} → {1}"),
  ("balloon_update_available_hint", "An update is available"),
  ("balloon_up_to_date", "You're on the latest version"),
  ("balloon_up_to_date_hint", "No updates found."),
  ("balloon_update_checking", "Checking for updates…"),
  ("balloon_updating", "Updating…"),
  ("balloon_update_applied", "dsh updated"),
  ("balloon_update_failed", "Update failed"),
  ("balloon_update_check_failed_hint", "dsh or npm not found; unable to check for updates."),
];

const RU: &[(&str, &str)] = &[
  ("status_healthy", "Работает (:PORT)"),
  ("status_warming", "Прогрев (Ns grace)"),
  ("status_unhealthy", "Нездоров (n/3)"),
  ("status_starting", "Запуск..."),
  ("status_start_failed", "Запуск не удался; повторим"),
  ("status_script_missing", "Скрипт запуска не найден"),
  ("status_restart_pending", "Ожидание рестарта"),
  ("status_stopped", "Остановлен"),
  ("status_needs_intervention", "Требуется вмешательство"),
  ("menu_dashboard", "Открыть панель"),
  ("menu_new_chat", "Новый диалог"),
  ("menu_agents", "Агенты"),
  ("menu_agents_none", "(нет запущенных агентов)"),
  ("menu_agents_waiting", "ждёт ввода"),
  ("menu_agent_refresh", "Обновить"),
  ("menu_agent_show_log", "Показать лог"),
  ("menu_agent_stop", "Остановить агента"),
  ("agent_status_row", "Агентов запущено: N  (ждут: M)"),
  ("menu_autostart", "Автозапуск с Windows"),
  ("menu_sound", "Звук при завершении"),
  ("menu_sound_test", "Проверить звук"),
  ("menu_theme", "Тема"),
  ("menu_theme_auto", "Авто"),
  ("menu_theme_light", "Светлая"),
  ("menu_theme_dark", "Тёмная"),
  ("menu_zoom", "Масштаб"),
  ("menu_zoom_level", "Масштаб: {0}%"),
  ("menu_zoom_in", "Увеличить"),
  ("menu_zoom_out", "Уменьшить"),
  ("menu_zoom_reset", "Сбросить до 100%"),
  ("menu_notifications", "Уведомления"),
  ("menu_notifications_none", "(пока нет уведомлений)"),
  ("menu_notifications_clear", "Очистить историю уведомлений"),
  ("menu_restart", "Перезапустить dsh"),
  ("menu_stop", "Остановить dsh"),
  ("menu_exit", "Выход"),
  ("menu_copy_log", "Скопировать лог"),
  ("menu_check_updates", "Проверить обновления"),
  ("menu_update_now", "Обновить до v{0}"),
  ("menu_update_restart", "Обновить и перезапустить"),
  ("balloon_started", "Сервер dsh запущен"),
  ("balloon_recovered", "Сервер dsh восстановлен"),
  ("balloon_unhealthy", "Сервер dsh не отвечает"),
  ("balloon_crash", "Сервер dsh постоянно падает"),
  ("balloon_stopped", "Сервер dsh остановлен"),
  ("balloon_restarting", "Перезапуск сервера dsh…"),
  (
    "balloon_restart_cap_exceeded",
    "dsh постоянно падает; автоперезапуск остановлен. Перезапустите вручную.",
  ),
  ("balloon_error", "ошибка"),
  ("balloon_agent_start", "агент запущен"),
  ("balloon_agent_start_hint", "{0} начал работу"),
  ("balloon_agent_waiting", "агент ждёт"),
  ("balloon_agent_waiting_hint", "{0} ждёт вашего ввода"),
  ("balloon_agent_finish", "агент завершил работу"),
  ("balloon_agent_finish_hint", "{0} закончил"),
  ("balloon_agent_stopped", "агент остановлен"),
  ("balloon_agent_stopped_hint", "{0} остановлен"),
  ("balloon_agent_log", "лог агента"),
  ("balloon_copied", "лог скопирован"),
  ("balloon_theme_applied", "тема: {0}"),
  ("balloon_update_available", "Доступна новая версия {0} → {1}"),
  ("balloon_update_available_hint", "Доступно обновление"),
  ("balloon_up_to_date", "Установлена последняя версия"),
  ("balloon_up_to_date_hint", "Обновления не найдены."),
  ("balloon_update_checking", "Проверка обновлений…"),
  ("balloon_updating", "Обновление…"),
  ("balloon_update_applied", "dsh обновлён"),
  ("balloon_update_failed", "Не удалось обновить"),
  ("balloon_update_check_failed_hint", "dsh или npm не найдены; проверка обновлений невозможна."),
];

const ZH: &[(&str, &str)] = &[
  ("status_healthy", "Healthy (:PORT)"),
  ("status_warming", "Warming up (Ns grace)"),
  ("status_unhealthy", "Unhealthy (n/3)"),
  ("status_starting", "Starting..."),
  ("status_start_failed", "Start failed; retry pending"),
  ("status_script_missing", "Start script missing"),
  ("status_restart_pending", "Restart pending"),
  ("status_stopped", "Stopped"),
  ("status_needs_intervention", "需要人工干预"),
  ("menu_dashboard", "打开面板"),
  ("menu_new_chat", "开启新对话"),
  ("menu_agents", "代理 (Agents)"),
  ("menu_agents_none", "(无运行中代理)"),
  ("menu_agents_waiting", "等待输入"),
  ("menu_agent_refresh", "刷新列表"),
  ("menu_agent_show_log", "查看日志"),
  ("menu_agent_stop", "停止代理"),
  ("agent_status_row", "运行中代理: N  (等待: M)"),
  ("menu_autostart", "开机自启"),
  ("menu_sound", "完成时播放声音"),
  ("menu_sound_test", "测试声音"),
  ("menu_theme", "主题"),
  ("menu_theme_auto", "自动"),
  ("menu_theme_light", "浅色"),
  ("menu_theme_dark", "深色"),
  ("menu_zoom", "缩放"),
  ("menu_zoom_level", "缩放：{0}%"),
  ("menu_zoom_in", "放大"),
  ("menu_zoom_out", "缩小"),
  ("menu_zoom_reset", "重置为100%"),
  ("menu_notifications", "通知"),
  ("menu_notifications_none", "(暂无通知)"),
  ("menu_notifications_clear", "清空通知记录"),
  ("menu_restart", "重启 dsh"),
  ("menu_stop", "停止 dsh"),
  ("menu_exit", "退出"),
  ("menu_copy_log", "复制最近日志"),
  ("menu_check_updates", "检查更新"),
  ("menu_update_now", "更新到 v{0}"),
  ("menu_update_restart", "更新并重启"),
  ("balloon_started", "dsh 服务已启动"),
  ("balloon_recovered", "dsh 服务已恢复"),
  ("balloon_unhealthy", "dsh 服务无响应"),
  ("balloon_crash", "dsh 服务反复崩溃"),
  ("balloon_stopped", "dsh 服务已停止"),
  ("balloon_restarting", "正在重启 dsh 服务…"),
  (
    "balloon_restart_cap_exceeded",
    "dsh 反复崩溃，已停止自动重启。请手动重启 dsh",
  ),
  ("balloon_error", "出错"),
  ("balloon_agent_start", "代理已启动"),
  ("balloon_agent_start_hint", "{0} 开始运行"),
  ("balloon_agent_waiting", "代理等待输入"),
  ("balloon_agent_waiting_hint", "{0} 等待你的输入"),
  ("balloon_agent_finish", "代理已完成"),
  ("balloon_agent_finish_hint", "{0} 已完成"),
  ("balloon_agent_stopped", "代理已停止"),
  ("balloon_agent_stopped_hint", "{0} 已停止"),
  ("balloon_agent_log", "代理日志"),
  ("balloon_copied", "日志已复制"),
  ("balloon_theme_applied", "主题: {0}"),
  ("balloon_update_available", "发现新版本 {0} → {1}"),
  ("balloon_update_available_hint", "有新版本可用"),
  ("balloon_up_to_date", "已是最新版本"),
  ("balloon_up_to_date_hint", "未发现新版本。"),
  ("balloon_update_checking", "检查更新中…"),
  ("balloon_updating", "正在更新…"),
  ("balloon_update_applied", "dsh 已更新"),
  ("balloon_update_failed", "更新失败"),
  ("balloon_update_check_failed_hint", "未找到 dsh 或 npm，无法检查更新。"),
];

impl I18n {
  pub fn resolve(config_language: &str) -> Self {
    let trimmed = config_language.trim().to_lowercase();
    let code = match trimmed.as_str() {
      "en" => "en",
      "ru" => "ru",
      "zh" => "zh",
      _ => {
        let ui = std::env::var("LANG").unwrap_or_default().to_lowercase();
        if ui.starts_with("ru") {
          "ru"
        } else if ui.starts_with("zh") {
          "zh"
        } else {
          "en"
        }
      }
    };
    Self::for_code(code)
  }

  pub fn for_code(code: &str) -> Self {
    let strings: HashMap<_, _> = match code {
      "ru" => RU.iter().copied().collect(),
      "zh" => ZH.iter().copied().collect(),
      _ => EN.iter().copied().collect(),
    };
    let code_static: &'static str = match code {
      "ru" => "ru",
      "zh" => "zh",
      _ => "en",
    };
    Self {
      code: code_static,
      strings,
    }
  }

  pub fn t<'a>(&self, key: &'a str) -> &'a str {
    self.strings.get(key).copied().unwrap_or(key)
  }

  /// Replace placeholders `{0}`, `{1}` with args (simple, not full format).
  pub fn format(&self, key: &str, args: &[&str]) -> String {
    let mut s = self.t(key).to_string();
    for (i, arg) in args.iter().enumerate() {
      s = s.replace(&format!("{{{}}}", i), arg);
    }
    s
  }

  pub fn status_healthy(&self, port: u16) -> String {
    self
      .t("status_healthy")
      .replace(":PORT", &format!(":{}", port))
  }

  pub fn status_warming(&self, secs: u64) -> String {
    self.t("status_warming").replace("Ns", &format!("{}s", secs))
  }

  pub fn status_unhealthy(&self, failures: u32) -> String {
    self
      .t("status_unhealthy")
      .replace("n/3", &format!("{}/3", failures.min(3)))
  }

  pub fn agent_status_row(&self, running: usize, waiting: usize) -> String {
    self
      .t("agent_status_row")
      .replace('N', &running.to_string())
      .replace('M', &waiting.to_string())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn en_default() {
    let i = I18n::resolve("en");
    assert_eq!(i.code, "en");
    assert_eq!(i.t("menu_exit"), "Exit");
  }

  #[test]
  fn ru_translation() {
    let i = I18n::for_code("ru");
    assert_eq!(i.code, "ru");
    assert_eq!(i.t("menu_exit"), "Выход");
  }

  #[test]
  fn unknown_code_falls_back_to_en() {
    let i = I18n::for_code("xx");
    assert_eq!(i.code, "en");
    assert_eq!(i.t("menu_dashboard"), "Open Dashboard");
  }

  #[test]
  fn format_placeholders() {
    let i = I18n::for_code("en");
    assert_eq!(i.format("balloon_agent_start_hint", &["agent-1"]), "agent-1 started running");
  }

  #[test]
  fn status_helpers() {
    let i = I18n::for_code("en");
    assert_eq!(i.status_healthy(3080), "Healthy (:3080)");
    assert_eq!(i.status_unhealthy(3), "Unhealthy (3/3)");
  }

  #[test]
  fn update_and_theme_keys_exist_without_raw_placeholders() {
    for code in ["en", "ru", "zh"] {
      let i = I18n::for_code(code);
      for key in [
        "balloon_up_to_date",
        "balloon_up_to_date_hint",
        "balloon_update_failed",
        "balloon_update_check_failed_hint",
      ] {
        let s = i.t(key);
        assert_ne!(s, key, "{} missing in {}", key, code);
        assert!(!s.contains('{'), "{} leaks a placeholder in {}", key, code);
      }
      // The theme title carries {0} by design; formatting must fill it.
      assert!(i.t("balloon_theme_applied").contains("{0}"));
      let themed = i.format("balloon_theme_applied", &["light"]);
      assert!(themed.contains("light") && !themed.contains('{'));
    }
  }
}