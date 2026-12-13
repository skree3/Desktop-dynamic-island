import { useEffect, useRef, useState } from "react";
import { useApp } from "../stores/app";
import { useIsland } from "../stores/island";
import { DEFAULT_TIMES, greetingText, nextGreeting } from "../utils/greeting";
import { useEvent } from "./common";

export function useGreetings() {
  const enabled = useApp((s) => !!s.settings?.appearance.greeting);
  // Изменение других настроек тоже присылает новый массив с теми же значениями.
  const schedule = useApp((s) => s.settings?.appearance.greetingTimes?.join(",") ?? DEFAULT_TIMES.join(","));
  const compact = useIsland((s) => s.mode === "compact" && !s.osd && !s.gameMode.active);
  const [visible, setVisible] = useState(!document.hidden);
  const [pending, setPending] = useState(0);
  const last = useRef(0);
  const reschedule = useRef<() => void>(() => {});

  function request(force = false) {
    if (!enabled || useIsland.getState().gameMode.active) return;
    const now = Date.now();
    // Включение дисплея, пробуждение и разблокировка часто идут друг за другом.
    if (!force && now >= last.current && now - last.current < 4500) return;
    last.current = now;
    setPending(now);
  }

  useEvent<string>("island://greet", (reason) => {
    reschedule.current();
    request(reason === "preview");
  });

  useEffect(() => {
    const changed = () => {
      setVisible(!document.hidden);
      if (!document.hidden) reschedule.current();
    };
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
  }, []);

  useEffect(() => {
    if (!enabled) {
      setPending(0);
      last.current = 0;
      return;
    }
    const start = window.setTimeout(() => request(), 600);
    return () => window.clearTimeout(start);
  }, [enabled]);

  useEffect(() => {
    if (!enabled) return;
    const times = schedule.split(",");
    let timer: number;
    const arm = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        request();
        arm();
      }, nextGreeting(times) + 50);
    };
    reschedule.current = arm;
    arm();
    return () => {
      reschedule.current = () => {};
      window.clearTimeout(timer);
    };
  }, [enabled, schedule]);

  useEffect(() => {
    if (!pending || !enabled) return;
    // Оповещение, раскрытая карточка или громкость не должны поглотить приветствие.
    // Долго отложенное приветствие теряет актуальность.
    const remaining = pending + 90_000 - Date.now();
    const show = compact && visible && remaining > 0;
    if (show) useIsland.getState().setGreeting(greetingText(schedule.split(",")));
    const timer = window.setTimeout(() => setPending(0), show ? 4000 : Math.max(0, remaining));
    return () => {
      window.clearTimeout(timer);
      if (show) useIsland.getState().setGreeting(null);
    };
  }, [pending, enabled, compact, visible, schedule]);
}
