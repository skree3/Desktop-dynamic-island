// Разделы: Общие, Внешний вид, Положение панели.

import { useEffect, useState } from "react";
import { emitTo } from "@tauri-apps/api/event";
import { DEFAULT_TIMES, GREETINGS, validTimes } from "../../utils/greeting";
import { Button, Note, Segmented, Slider, Spinner, Toggle } from "../../components/ui";
import { useAction } from "../../hooks/common";
import { formatBytes } from "../../utils/format";
import { ipc, on } from "../../services/ipc";
import { useApp } from "../../stores/app";
import type { AnimationLevel, UpdateInfo, UpdateProgress } from "../../types";
import { Field, Group, Page } from "../components";

export function GeneralSection() {
  const s = useApp((x) => x.settings)!;
  const db = useApp((x) => x.db);
  const update = useApp((x) => x.update);
  const { error, run } = useAction();
  return (
    <Page title="Общие" description="Запуск, фоновая работа и поведение панели.">
      {db?.warning && <Note kind="warn">{db.warning}</Note>}
      <Group title="Запуск">
        <Field label="Запускать вместе с системой" description="Desktop Island будет стартовать при входе в систему (свёрнутым в трей, если включено ниже).">
          <Toggle checked={s.general.launchAtStartup} onChange={(v) => run(() => update("general", { launchAtStartup: v }))} />
        </Field>
        <Field label="Работа в фоне" description="Закрытие окон не завершает приложение. Полный выход — через меню трея.">
          <Toggle checked={s.general.backgroundMode} onChange={(v) => run(() => update("general", { backgroundMode: v }))} />
        </Field>
      </Group>
      <Group title="Панель">
        <Field label="Показать / скрыть панель">
          <Button onClick={() => run(() => ipc.islandToggle())}>Переключить</Button>
        </Field>
        <Field label="Скрыть временно" description="Панель вернётся автоматически.">
          <div className="row gap">
            <Button onClick={() => run(() => ipc.islandHideTemporarily(15))}>15 минут</Button>
            <Button onClick={() => run(() => ipc.islandHideTemporarily(60))}>1 час</Button>
          </div>
        </Field>
        <Field label="Завершить Desktop Island" description="Останавливает все модули и закрывает приложение.">
          <Button variant="danger" onClick={() => run(() => ipc.quit())}>Выйти</Button>
        </Field>
      </Group>
      <UpdatesGroup />
      {error && <Note kind="error">{error}</Note>}
    </Page>
  );
}

function GreetingSettings() {
  const enabled = useApp((s) => s.settings!.appearance.greeting);
  const saved = useApp((s) => s.settings!.appearance.greetingTimes);
  const update = useApp((s) => s.update);
  const [draft, setDraft] = useState<string[] | null>(null);
  const times = draft ?? saved;
  const valid = validTimes(times);
  const changed = times.some((t, i) => t !== saved[i]);
  const { busy, run, error } = useAction();
  const save = (values: string[]) => run(async () => {
    await update("appearance", { greetingTimes: values });
    setDraft(null);
  });
  return (
    <Group title="Приветствия">
      <Field label="Показывать приветствия" description="При запуске, пробуждении, разблокировке и в начале каждого периода по местному времени.">
        <Toggle checked={enabled} disabled={busy} label="Приветствия" onChange={(greeting) => run(() => update("appearance", { greeting }))} />
      </Field>
      {enabled && (
        <>
          {GREETINGS.map((text, i) => (
            <Field key={text} label={text} description={valid ? `До ${times[(i + 1) % 4]}` : undefined}>
              <label className="row gap">
                С
                <input className="input" type="time" aria-label={`Начало периода «${text}»`} value={times[i]}
                  style={{ width: 120 }} disabled={busy}
                  onChange={(e) => setDraft(times.map((v, j) => i === j ? e.target.value : v))} />
              </label>
            </Field>
          ))}
          {!valid && <Note kind="error">Укажите четыре разных времени по порядку от утра до ночи. Ночь может начинаться после полуночи.</Note>}
          <div className="row gap" style={{ padding: "12px 16px", flexWrap: "wrap" }}>
            <Button disabled={busy || changed} onClick={() => run(() => emitTo("island", "island://greet", "preview"))}>
              Показать сейчас
            </Button>
            <Button variant="primary" disabled={busy || !valid || !changed} onClick={() => save(times)}>Сохранить</Button>
            <Button disabled={busy} onClick={() => save(DEFAULT_TIMES)}>По умолчанию</Button>
          </div>
        </>
      )}
      {error && <Note kind="error">{error}</Note>}
    </Group>
  );
}

export function AppearanceSection() {
  const a = useApp((x) => x.settings!.appearance);
  const update = useApp((x) => x.update);
  const set = (p: Partial<typeof a>) => update("appearance", p).catch(() => {});
  return (
    <Page title="Внешний вид">
      <Group title="Язык / Language">
        <Field label="Язык интерфейса">
          <Segmented
            value={a.language ?? "ru"}
            onChange={(language) => set({ language })}
            options={[
              { value: "ru", label: "Русский" },
              { value: "en", label: "English" },
            ]}
          />
        </Field>
      </Group>
      <Group title="Остров">
        <Field label="Стиль острова" description={STYLE_HINT[a.islandStyle ?? "solid"]}>
          <Segmented
            value={a.islandStyle ?? "solid"}
            onChange={(islandStyle) => set({ islandStyle })}
            options={[
              { value: "solid", label: "Обычный" },
              { value: "glass", label: "Стекло" },
              { value: "neon", label: "Неон" },
              { value: "aura", label: "Аура" },
              { value: "graphite", label: "Графит" },
            ]}
          />
        </Field>
        <Field label="Громкость в острове" description="Клавиши громкости показывают уровень в острове, а плашка Windows больше не появляется">
          <Toggle checked={a.osdVolume ?? true} label="Громкость в острове" onChange={(osdVolume) => set({ osdVolume })} />
        </Field>
        <Field label="Яркость в острове" description="Уровень яркости в острове. Плашку яркости Windows скрыть нельзя: клавиши яркости обрабатывает драйвер ноутбука">
          <Toggle checked={a.osdBrightness ?? true} label="Яркость в острове" onChange={(osdBrightness) => set({ osdBrightness })} />
        </Field>
        <Field label="Цвет острова">
          <Segmented
            value={a.islandTone ?? "graphite"}
            onChange={(islandTone) => set({ islandTone })}
            options={[
              { value: "graphite", label: "Графит" },
              { value: "grey", label: "Серый" },
              { value: "black", label: "Чёрный" },
            ]}
          />
        </Field>
        <Field label="Полоска в полноэкранном режиме" description="Во время полноэкранного видео остров сжимается в тонкую полоску — наведите на неё, чтобы вернуть">
          <Toggle checked={a.fullscreenStrip ?? true} label="Полоска" onChange={(fullscreenStrip) => set({ fullscreenStrip })} />
        </Field>
      </Group>
      <GreetingSettings />
      <Group title="Окно настроек">
        <Field label={`Непрозрачность: ${Math.round((a.settingsOpacity ?? 1) * 100)}%`}>
          <Slider value={Math.round((a.settingsOpacity ?? 1) * 100)} min={40} max={100} onCommit={(v) => set({ settingsOpacity: v / 100 })} />
        </Field>
        <Field label="Эффект под окном" description="Только Windows 11 и только при неполной непрозрачности">
          <Segmented
            value={a.settingsEffect ?? "none"}
            onChange={(settingsEffect) => set({ settingsEffect })}
            options={[
              { value: "none", label: "Нет" },
              { value: "mica", label: "Mica" },
              { value: "acrylic", label: "Акрил" },
            ]}
          />
        </Field>
        <Field label="Обои" description={a.wallpaper ? "Своя картинка выбрана" : "Своя картинка на фоне окна настроек"}>
          <span className="row gap">
            <Button onClick={() => ipc.wallpaperPick().catch(() => {})}>Выбрать</Button>
            {a.wallpaper && <Button onClick={() => ipc.wallpaperClear().catch(() => {})}>Убрать</Button>}
          </span>
        </Field>
        {a.wallpaper && (
          <Field label={`Затемнение обоев: ${Math.round((a.wallpaperDim ?? 0.45) * 100)}%`}>
            <Slider value={Math.round((a.wallpaperDim ?? 0.45) * 100)} min={0} max={90} onCommit={(v) => set({ wallpaperDim: v / 100 })} />
          </Field>
        )}
        {a.wallpaper && (
          <Field label={`Размытие обоев: ${a.wallpaperBlur ?? 12} px`}>
            <Slider value={a.wallpaperBlur ?? 12} min={0} max={40} onCommit={(v) => set({ wallpaperBlur: v })} />
          </Field>
        )}
      </Group>
      <Group title="Тема">
        <Field label="Режим">
          <Segmented
            value={a.mode}
            onChange={(mode) => set({ mode })}
            options={[
              { value: "system", label: "Системная" },
              { value: "dark", label: "Тёмная" },
              { value: "light", label: "Светлая" },
            ]}
          />
        </Field>
        <Field label="Цветовая схема" description="Выбор и импорт тем — в разделе «Темы».">
          <Button onClick={() => ipc.openSettings("themes")}>Открыть темы</Button>
        </Field>
      </Group>
      <Group title="Панель">
        <Field label={`Непрозрачность: ${Math.round(a.opacity * 100)}%`}>
          <Slider value={Math.round(a.opacity * 100)} min={35} max={100} onCommit={(v) => set({ opacity: v / 100 })} />
        </Field>
        <Field label={`Скругление раскрытой панели: ${a.radius}px`}>
          <Slider value={a.radius} min={6} max={40} onCommit={(v) => set({ radius: v })} />
        </Field>
        <Field label={`Масштаб: ${Math.round(a.scale * 100)}%`}>
          <Slider value={Math.round(a.scale * 100)} min={75} max={150} step={5} onCommit={(v) => set({ scale: v / 100 })} />
        </Field>
      </Group>
      <Group title="Анимации">
        <Field label="Уровень анимаций" description="«Упрощённые» и «Выключены» снижают нагрузку на GPU.">
          <Segmented<AnimationLevel>
            value={a.animations}
            onChange={(animations) => set({ animations })}
            options={[
              { value: "full", label: "Полные" },
              { value: "reduced", label: "Упрощённые" },
              { value: "off", label: "Выключены" },
            ]}
          />
        </Field>
        <Field label={`Скорость анимаций: ×${a.animationSpeed.toFixed(2)}`}>
          <Slider value={a.animationSpeed * 100} min={25} max={300} step={5} onCommit={(v) => set({ animationSpeed: v / 100 })} />
        </Field>
      </Group>
    </Page>
  );
}

export function PositionSection() {
  const p = useApp((x) => x.settings!.position);
  const update = useApp((x) => x.update);
  const { error, run } = useAction();
  return (
    <Page title="Положение">
      <div className="pos-picker">
        {(["edge", "float"] as const).map((style) => (
          <button
            key={style}
            type="button"
            className={`pos-card ${p.style === style ? "on" : ""}`}
            aria-pressed={p.style === style}
            onClick={() => run(() => update("position", { style }).then(() => ipc.islandCenter()))}
          >
            <span className="pos-desk">
              <span className={`pos-isle ${style}`} />
            </span>
            <span className="pos-label">
              <span className="pos-dot" />
              {style === "edge" ? "У края экрана" : "Плавающий"}
            </span>
          </button>
        ))}
      </div>
      <Group>
        <Field label="Закрепить положение" description="Запрещает перетаскивание панели.">
          <Toggle checked={p.locked} onChange={(v) => run(() => update("position", { locked: v }))} />
        </Field>
        <Field label="Поставить по центру" description="Возвращает панель к верхнему краю по центру текущего монитора. Та же кнопка есть в самой панели (значок прицела) и в меню трея.">
          <Button variant="primary" onClick={() => run(() => ipc.islandCenter())}>По центру</Button>
        </Field>
      </Group>
      <Group title="Сохранённые положения">
        {Object.keys(p.placements).length === 0 && <div className="muted small">Используется положение по умолчанию.</div>}
        {Object.entries(p.placements).map(([k, v]) => (
          <Field key={k} label={k.replace(/^\\\\\.\\/, "")}description={`Центр: ${Math.round(v.relX * 100)}% ширины, отступ сверху ${Math.round(v.top)} px`} />
        ))}
        <div className="small muted">Положение хранится относительно каждого монитора, поэтому корректно переживает смену разрешения и переподключение дисплея.</div>
      </Group>
      {error && <Note kind="error">{error}</Note>}
    </Page>
  );
}

const STYLE_HINT: Record<string, string> = {
  solid: "Сплошной цвет острова или градиент своей темы",
  glass: "Жидкое стекло: полупрозрачный остров со световым ободком и бликом за курсором",
  neon: "Светящаяся обводка цветом акцента, вспыхивает при уведомлении",
  aura: "Переливающийся градиент по краю острова",
  graphite: "Тёмный металл с мягким бликом",
};

function UpdateStatus({ state }: { state: UpdateProgress }) {
  const { stage, total, downloaded } = state;
  const percent = total ? Math.floor((downloaded * 100) / total) : null;
  const label = {
    preparing: "Подготавливаем обновление…",
    downloading: total ? `Загружено ${formatBytes(downloaded)} из ${formatBytes(total)} · ${percent}%` : `Загружено ${formatBytes(downloaded)}`,
    verifying: "Проверяем контрольную сумму SHA-256…",
    installing: "Устанавливаем обновление. Остров перезапустится автоматически.",
  }[stage];
  return (
    <div role="status" style={{ padding: "8px 16px 14px" }}>
      {label}
      <progress style={{ width: "100%", accentColor: "var(--accent)" }} max={100}
        value={stage === "downloading" ? percent ?? undefined : undefined} aria-label="Обновление приложения" />
    </div>
  );
}

function UpdatesGroup() {
  const s = useApp((x) => x.settings!.general);
  const update = useApp((x) => x.update);
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const { error, busy, run } = useAction();
  useEffect(() => {
    // Сначала подписываемся, затем получаем состояние уже начавшейся установки.
    let live = true;
    let checked = false;
    let changed = false;
    const subs = [
      on<UpdateInfo>("updater://checked", (v) => { checked = true; if (live) setInfo(v); }),
      on<UpdateProgress | null>("updater://progress", (v) => { changed = true; if (live) setProgress(v); }),
    ];
    Promise.all(subs).then(async () => {
      const [last, current] = await Promise.all([ipc.updateLast(), ipc.updateProgress()]);
      if (live && !checked) setInfo(last);
      if (live && !changed) setProgress(current);
    }).catch(() => {});
    return () => {
      live = false;
      subs.forEach((sub) => sub.then((off) => off()).catch(() => {}));
    };
  }, []);
  const check = () => run(async () => setInfo(await ipc.updateCheck()));
  const releases = info?.pageUrl || "https://github.com/skree3/Desktop-dynamic-island/releases/latest";
  const disabled = busy || !!progress;
  return (
    <Group title="Обновления">
      <Field label="Проверять обновления автоматически" description="При запуске и раз в сутки остров проверяет новые версии на GitHub. Перед установкой появится уведомление.">
        <Toggle checked={s.checkUpdates} disabled={disabled} onChange={(v) => run(() => update("general", { checkUpdates: v }))} />
      </Field>
      <Field
        label="Проверить сейчас"
        description={info ? (
          <>
            {info.available ? `Доступна версия ${info.latest} (у вас ${info.current})` : `У вас последняя версия ${info.current}`}
            <br />Проверено {new Date(info.checkedAt).toLocaleString("ru-RU")}
          </>
        ) : undefined}
      >
        <div className="row gap">
          <Button onClick={check} disabled={disabled}>{busy && !progress ? <Spinner size={14} /> : "Проверить"}</Button>
          {info?.available && (
            <Button variant="primary" disabled={disabled} onClick={() => run(() => ipc.updateInstall())}>
              {info.method === "page" ? "Открыть страницу загрузки" : "Обновить и перезапустить"}
            </Button>
          )}
        </div>
      </Field>
      {progress && <UpdateStatus state={progress} />}
      {info?.available && info.notes && (
        <details style={{ padding: "10px 16px" }}>
          <summary style={{ cursor: "pointer" }}>Что нового в {info.latest}</summary>
          <div style={{ whiteSpace: "pre-line", overflowWrap: "anywhere", marginTop: 8 }}>{info.notes}</div>
        </details>
      )}
      {error && (
        <Note kind="error">
          {error}
          <div style={{ marginTop: 8 }}>
            <Button small onClick={() => ipc.openUrl(releases).catch(() => {})}>
              Открыть страницу релизов
            </Button>
          </div>
        </Note>
      )}
    </Group>
  );
}
