import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { errorText, invokeCmd } from "@/api";
import { useApp } from "@/AppContext";
import { PageHeader } from "@/components/ui/page-header";
import { Icon } from "@/lib/appFormat";

const PRICING_RATE_KEYS = ["input", "output", "cacheRead", "cacheWrite"];
const PRICING_RATE_LABELS = ["输入", "输出", "缓存读", "缓存写"];
const PRICING_RATE_RE = /^(?:[0-9]{1,7}(?:\.[0-9]{0,6})?|\.[0-9]{1,6})$/;
const WEEKDAY_NAMES = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

type PeakWindowInput = { weekdays: number[]; start: string; end: string };

interface PricingEditor {
  model: string;
  history: any[];
  rates: string[];
  peakEnabled: boolean;
  peakRates: string[];
  peakTimeZone: string;
  windows: PeakWindowInput[];
  originalPeak: any;
  historyOpen: boolean;
  saving: boolean;
  saveError: string;
}

function parseEffectiveAtMs(value: any): number | null {
  const raw = String(value == null ? "" : value).trim();
  if (!raw) return null;
  let text = raw;
  if (/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}/.test(text)) {
    text = text.replace(" ", "T");
    text = text.replace(/([+-]\d{2})$/, "$1:00");
  }
  const ms = Date.parse(text);
  return Number.isFinite(ms) ? ms : null;
}

function fmtEffectiveAt(value: any, timeZone?: string): string {
  const ms = parseEffectiveAtMs(value);
  if (ms == null) return String(value == null ? "—" : value);
  const zone = timeZone || "Asia/Shanghai";
  try {
    const parts = new Intl.DateTimeFormat("zh-CN", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).formatToParts(new Date(ms));
    const map: Record<string, string> = {};
    parts.forEach((part) => {
      map[part.type] = part.value;
    });
    return `${map.year}-${map.month}-${map.day} ${map.hour}:${map.minute}`;
  } catch {
    try {
      return new Date(ms).toLocaleString("zh-CN", { hour12: false });
    } catch {
      return String(value);
    }
  }
}

function validPricingModel(value: any): boolean {
  const text = String(value == null ? "" : value);
  if (!text) return false;
  if (Array.from(text).length > 256) return false;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return false;
  }
  return true;
}

function validIanaTimeZone(zone: string): boolean {
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: zone });
    return true;
  } catch {
    return false;
  }
}

function normalizeRateText(raw: any): string {
  let text = String(raw == null ? "" : raw).trim().replace(/,/g, ".");
  if (text === "") return "0";
  if (text.charAt(0) === ".") text = `0${text}`;
  if (text.charAt(text.length - 1) === ".") text = text.slice(0, -1);
  const parts = text.split(".");
  const intPart = parts[0].replace(/^0+/, "") || "0";
  return parts.length > 1 ? `${intPart}.${parts.slice(1).join(".")}` : intPart;
}

function rateText(value: any): string {
  if (value == null || value === "") return "0";
  return String(value);
}

function checkRate(raw: any): { ok: boolean; value: string; error: string } {
  const text = String(raw == null ? "" : raw).trim().replace(/,/g, ".");
  if (text === "") return { ok: true, value: "0", error: "" };
  if (!PRICING_RATE_RE.test(text)) {
    return { ok: false, value: "", error: "须为 0–1,000,000 之间的数字，最多 6 位小数" };
  }
  const num = Number(text);
  if (!Number.isFinite(num) || num < 0 || num > 1000000) {
    return { ok: false, value: "", error: "须为 0–1,000,000 之间的数字，最多 6 位小数" };
  }
  return { ok: true, value: normalizeRateText(raw), error: "" };
}

function parseWindowMinute(raw: any): number | null {
  const text = String(raw == null ? "" : raw).trim();
  if (text === "24:00") return 1440;
  if (!/^[0-9]{2}:[0-9]{2}$/.test(text)) return null;
  const hour = Number(text.slice(0, 2));
  const minute = Number(text.slice(3, 5));
  if (hour >= 24 || minute >= 60) return null;
  return hour * 60 + minute;
}

function minuteLabel(minute: any): string {
  const n = Number(minute);
  if (!Number.isFinite(n) || n < 0) return "00:00";
  const value = Math.min(1440, Math.round(n));
  if (value === 1440) return "24:00";
  const hour = Math.floor(value / 60);
  const mins = value % 60;
  return `${String(hour).padStart(2, "0")}:${String(mins).padStart(2, "0")}`;
}

function normalizePeakShape(peak: any) {
  const rates = peak && peak.rates && typeof peak.rates === "object" ? peak.rates : {};
  const windows = Array.isArray(peak && peak.windows) ? peak.windows : [];
  return {
    rates: {
      input: normalizeRateText(rates.input),
      output: normalizeRateText(rates.output),
      cacheRead: normalizeRateText(rates.cacheRead),
      cacheWrite: normalizeRateText(rates.cacheWrite),
    },
    timeZone: String(peak && peak.timeZone != null ? peak.timeZone : "").trim(),
    windows: windows.map((win: any) => ({
      weekdays: Array.from(
        new Set(
          (Array.isArray(win && win.weekdays) ? win.weekdays : [])
            .map(Number)
            .filter((day: number) => Number.isInteger(day) && day >= 0 && day <= 6)
        )
      ).sort((a: number, b: number) => a - b),
      startMinute: Number(win && win.startMinute),
      endMinute: Number(win && win.endMinute),
    })),
  };
}

function peakEquals(built: any, original: any): boolean {
  if (!built || !original) return false;
  return JSON.stringify(normalizePeakShape(built)) === JSON.stringify(normalizePeakShape(original));
}

function validateEditor(ed: PricingEditor) {
  const result: any = {
    ok: false,
    firstError: "",
    rates: [],
    peakRates: [],
    timeZone: { ok: true, error: "" },
    windows: [],
    payload: null,
  };
  const values: any[] = [];
  ed.rates.forEach((raw, index) => {
    const checked = checkRate(raw);
    result.rates.push(checked.ok ? { ok: true, error: "" } : { ok: false, error: checked.error });
    values.push(checked.ok ? checked.value : null);
    if (!checked.ok && !result.firstError) {
      result.firstError = `谷价${PRICING_RATE_LABELS[index]}：${checked.error}`;
    }
  });
  let peak: any = null;
  if (ed.peakEnabled) {
    const peakValues: any[] = [];
    ed.peakRates.forEach((raw, index) => {
      const checked = checkRate(raw);
      result.peakRates.push(checked.ok ? { ok: true, error: "" } : { ok: false, error: checked.error });
      peakValues.push(checked.ok ? checked.value : null);
      if (!checked.ok && !result.firstError) {
        result.firstError = `峰价${PRICING_RATE_LABELS[index]}：${checked.error}`;
      }
    });
    const zone = String(ed.peakTimeZone == null ? "" : ed.peakTimeZone).trim();
    let zoneError = "";
    if (!zone) zoneError = "请填写峰价时区（IANA 时区，如 Asia/Shanghai）";
    else if (Array.from(zone).length > 100) zoneError = "峰价时区不能超过 100 个字符";
    else if (!validIanaTimeZone(zone)) zoneError = "无效的 IANA 时区，例如 Asia/Shanghai";
    result.timeZone = { ok: !zoneError, error: zoneError };
    if (zoneError && !result.firstError) result.firstError = `峰价时区：${zoneError}`;
    if (!ed.windows.length) {
      result.windows.push({
        ok: false,
        daysError: "至少保留一个峰价时段",
        startError: "",
        endError: "",
        timeError: "",
      });
      if (!result.firstError) result.firstError = "启用峰价时至少需要一个峰价时段";
    } else {
      const windowsOut: any[] = [];
      ed.windows.forEach((win, index) => {
        const days = Array.from(
          new Set(
            (Array.isArray(win.weekdays) ? win.weekdays : [])
              .map(Number)
              .filter((day) => Number.isInteger(day) && day >= 0 && day <= 6)
          )
        ).sort((a, b) => a - b);
        const daysError = days.length ? "" : "至少选择一天";
        const startMin = parseWindowMinute(win.start);
        const endMin = parseWindowMinute(win.end);
        let startError = "";
        let endError = "";
        if (startMin == null || startMin >= 1440) startError = "起始时间须为 HH:mm（00:00–23:59）";
        if (endMin == null || endMin > 1440) endError = "结束时间须为 HH:mm（00:00–23:59，可填 24:00）";
        let timeError = "";
        if (!startError && !endError && startMin === endMin) timeError = "起止时间不能相同";
        const errors = [daysError, startError, endError, timeError].filter(Boolean);
        const ok = errors.length === 0;
        if (!ok && !result.firstError) {
          result.firstError = `峰价时段 ${index + 1}：${errors.join("；")}`;
        }
        result.windows.push({ ok, daysError, startError, endError, timeError });
        windowsOut.push({ weekdays: days, startMinute: startMin, endMinute: endMin });
      });
      if (
        peakValues.every((value) => value != null) &&
        !zoneError &&
        result.windows.every((win: any) => win.ok)
      ) {
        const built = {
          rates: {
            input: peakValues[0],
            output: peakValues[1],
            cacheRead: peakValues[2],
            cacheWrite: peakValues[3],
          },
          timeZone: zone,
          windows: windowsOut,
        };
        peak = ed.originalPeak && peakEquals(built, ed.originalPeak) ? ed.originalPeak : built;
      }
    }
  }
  const ratesOk = values.every((value) => value != null);
  const peakOk =
    !ed.peakEnabled ||
    (result.timeZone.ok &&
      result.windows.length > 0 &&
      result.windows.every((win: any) => win.ok) &&
      result.peakRates.every((check: any) => check.ok));
  result.ok = ratesOk && peakOk && !result.firstError;
  if (result.ok) {
    result.payload = {
      rates: {
        input: values[0],
        output: values[1],
        cacheRead: values[2],
        cacheWrite: values[3],
      },
      peak,
    };
  }
  return result;
}

export default function PricingPage({ active }: { active: boolean }) {
  const app = useApp();
  const { snapshot, refreshState, toast, sessionKey } = app;
  const [res, setRes] = useState<any>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [usageOrder, setUsageOrder] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  const [editor, setEditor] = useState<PricingEditor | null>(null);
  const [inlineDirty, setInlineDirty] = useState<Record<string, string[]>>({});
  const [inlineInvalid, setInlineInvalid] = useState<Record<string, number[]>>({});
  const [inlineSaving, setInlineSaving] = useState(false);
  const [inlineError, setInlineError] = useState("");
  const keyRef = useRef("");

  const accountKey = snapshot?.account
    ? `${snapshot.account.userId}|${snapshot.apiBaseUrl}`
    : "guest";

  const displayTimeZone = () => {
    const tz = res && res.ok && res.settings && res.settings.display ? res.settings.display.timeZone : "";
    return tz || "Asia/Shanghai";
  };

  const loadSettings = useCallback(
    async (force: boolean) => {
      if (!snapshot) {
        try {
          await refreshState();
        } catch (err) {
          setError(errorText(err));
          return;
        }
      }
      if (!snapshot?.account) {
        setLoading(false);
        setError(null);
        return;
      }
      if (!force && res && keyRef.current === accountKey) return;
      setLoading(true);
      setError(null);
      try {
        const next = await invokeCmd("get_usage_settings");
        setRes(next);
        keyRef.current = accountKey;
        try {
          const usage = await invokeCmd("get_usage", {
            period: "all",
            tool: null,
            model: null,
          });
          const models = usage?.report?.options?.models;
          if (Array.isArray(models)) {
            setUsageOrder(
              models
                .map((item: any) => (typeof item === "string" ? item : item?.key))
                .filter((key: any) => typeof key === "string" && key)
            );
          }
        } catch {
          /* 排序仅为展示优化，用量接口失败不影响定价管理 */
        }
      } catch (err) {
        setError(errorText(err));
        setRes(null);
      } finally {
        setLoading(false);
      }
    },
    [accountKey, refreshState, snapshot, res]
  );

  useEffect(() => {
    if (active) void loadSettings(false);
  }, [active, accountKey, sessionKey, refreshState]);

  useEffect(() => {
    if (sessionKey !== 0) {
      setQuery("");
      setEditor(null);
      setInlineDirty({});
      setInlineInvalid({});
      setInlineSaving(false);
      setInlineError("");
      keyRef.current = "";
      if (active) void loadSettings(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionKey]);

  const settings = res && res.ok && res.settings ? res.settings : {};
  const prices: any[] = Array.isArray(settings.prices) ? settings.prices : [];

  const pricingModelRecord = useCallback(
    (model: string) => prices.find((item) => item && item.model === model) || null,
    [prices]
  );

  const pricingBaseRates = (item: any): string[] => {
    const versions = item && Array.isArray(item.versions) ? item.versions : [];
    const latest = versions.length ? versions[0] : null;
    const rates = latest && latest.rates && typeof latest.rates === "object" ? latest.rates : {};
    return PRICING_RATE_KEYS.map((key) => rateText(rates[key]));
  };

  const createEditor = useCallback(
    (model: string): PricingEditor => {
      const record = pricingModelRecord(model);
      const history = record && Array.isArray(record.versions) ? record.versions.slice() : [];
      const latest = history.length ? history[0] : null;
      const rates = latest && latest.rates && typeof latest.rates === "object" ? latest.rates : {};
      const peak = latest && latest.peak && typeof latest.peak === "object" ? latest.peak : null;
      const peakRates = peak && peak.rates && typeof peak.rates === "object" ? peak.rates : {};
      const windows: PeakWindowInput[] =
        peak && Array.isArray(peak.windows) && peak.windows.length
          ? peak.windows.map((win: any) => ({
              weekdays: Array.from(
                new Set(
                  (Array.isArray(win && win.weekdays) ? win.weekdays : [])
                    .map(Number)
                    .filter((day: number) => Number.isInteger(day) && day >= 0 && day <= 6)
                )
              ).sort((a: number, b: number) => a - b),
              start: minuteLabel(win && win.startMinute != null ? win.startMinute : 0),
              end: minuteLabel(win && win.endMinute != null ? win.endMinute : 0),
            }))
          : [{ weekdays: [0, 1, 2, 3, 4], start: "09:00", end: "18:00" }];
      const displayZone = displayTimeZone();
      const peakZone = peak && peak.timeZone != null ? String(peak.timeZone) : "";
      return {
        model,
        history,
        rates: PRICING_RATE_KEYS.map((key) => rateText(rates[key])),
        peakEnabled: !!peak,
        peakRates: PRICING_RATE_KEYS.map((key) => rateText(peakRates[key])),
        peakTimeZone: peakZone.trim() ? peakZone : displayZone || "Asia/Shanghai",
        windows,
        originalPeak: peak,
        historyOpen: false,
        saving: false,
        saveError: "",
      };
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [prices, res]
  );

  const validation = useMemo(() => (editor ? validateEditor(editor) : null), [editor]);

  const inlineDirtyCount = useMemo(() => {
    let count = 0;
    Object.keys(inlineDirty).forEach((model) => {
      const record = pricingModelRecord(model);
      if (!record) return;
      const base = pricingBaseRates(record);
      const values = inlineDirty[model] || [];
      PRICING_RATE_KEYS.forEach((_key, index) => {
        if (values[index] != null && values[index] !== base[index]) count += 1;
      });
    });
    return count;
  }, [inlineDirty, pricingModelRecord, prices]);

  const discardInline = () => {
    if (inlineSaving) return;
    setInlineDirty({});
    setInlineInvalid({});
    setInlineError("");
  };

  const saveInline = async () => {
    if (inlineSaving) return;
    const models = Object.keys(inlineDirty || {});
    if (!models.length) return;
    const prepared: { model: string; payload: any }[] = [];
    const invalidMap: Record<string, number[]> = {};
    let firstError = "";
    models.forEach((model) => {
      const record = pricingModelRecord(model);
      if (!record) return;
      const ed = createEditor(model);
      const draft = inlineDirty[model];
      if (Array.isArray(draft)) {
        ed.rates = PRICING_RATE_KEYS.map((_key, index) =>
          draft[index] != null ? draft[index] : ed.rates[index]
        );
      }
      const result = validateEditor(ed);
      if (!result.ok || !result.payload) {
        const invalidIndexes: number[] = [];
        result.rates.forEach((check: any, index: number) => {
          if (!check.ok) invalidIndexes.push(index);
        });
        invalidMap[model] = invalidIndexes;
        if (!firstError) firstError = `${model}：${result.firstError || "定价校验失败"}`;
        return;
      }
      prepared.push({ model, payload: result.payload });
    });
    setInlineInvalid(invalidMap);
    if (firstError) {
      setInlineError(firstError);
      return;
    }
    setInlineError("");
    setInlineSaving(true);
    const saved: string[] = [];
    try {
      for (const item of prepared) {
        await invokeCmd("save_usage_price", {
          model: item.model,
          rates: item.payload.rates,
          peak: item.payload.peak,
        });
        saved.push(item.model);
      }
      setInlineSaving(false);
      setInlineInvalid({});
      setInlineError("");
      setInlineDirty({});
      toast("定价已保存", "ok");
      keyRef.current = "";
      await loadSettings(true);
    } catch (err) {
      setInlineSaving(false);
      const message = `保存失败：${errorText(err)}`;
      setInlineError(message);
      toast(message, "err");
      if (saved.length) {
        setInlineDirty((current) => {
          const next = { ...current };
          saved.forEach((model) => delete next[model]);
          return next;
        });
        keyRef.current = "";
        await loadSettings(true);
      }
    }
  };

  const openEditor = (model: string) => {
    const name = String(model == null ? "" : model);
    if (!name) return;
    setEditor(createEditor(name));
  };

  const saveEditor = async () => {
    if (!editor || editor.saving) return;
    const result = validateEditor(editor);
    if (!result.ok) return;
    setEditor((ed) => (ed ? { ...ed, saving: true, saveError: "" } : ed));
    try {
      await invokeCmd("save_usage_price", {
        model: editor.model,
        rates: result.payload.rates,
        peak: result.payload.peak,
      });
      setEditor(null);
      toast("定价已保存", "ok");
      keyRef.current = "";
      await loadSettings(true);
    } catch (err) {
      setEditor((ed) => (ed ? { ...ed, saving: false, saveError: errorText(err) } : ed));
    }
  };

  const updateEditorRate = (prefix: "offpeak" | "peak", index: number, value: string) => {
    setEditor((ed) => {
      if (!ed) return ed;
      const list = prefix === "peak" ? ed.peakRates.slice() : ed.rates.slice();
      list[index] = value;
      return {
        ...ed,
        rates: prefix === "offpeak" ? list : ed.rates,
        peakRates: prefix === "peak" ? list : ed.peakRates,
        saveError: "",
      };
    });
  };

  const updateWindow = (index: number, patch: Partial<PeakWindowInput>) => {
    setEditor((ed) => {
      if (!ed) return ed;
      const windows = ed.windows.slice();
      windows[index] = { ...windows[index], ...patch };
      return { ...ed, windows, saveError: "" };
    });
  };

  const addWindow = () => {
    setEditor((ed) =>
      ed
        ? {
            ...ed,
            windows: [...ed.windows, { weekdays: [0, 1, 2, 3, 4], start: "09:00", end: "18:00" }],
            saveError: "",
          }
        : ed
    );
  };

  const removeWindow = (index: number) => {
    setEditor((ed) => {
      if (!ed || ed.windows.length <= 1) return ed;
      return { ...ed, windows: ed.windows.filter((_win, i) => i !== index), saveError: "" };
    });
  };

  const toggleWeekday = (windowIndex: number, day: number) => {
    setEditor((ed) => {
      if (!ed) return ed;
      const windows = ed.windows.slice();
      const win = windows[windowIndex];
      if (!win) return ed;
      const set = new Set(win.weekdays);
      if (set.has(day)) set.delete(day);
      else set.add(day);
      windows[windowIndex] = { ...win, weekdays: Array.from(set).sort((a, b) => a - b) };
      return { ...ed, windows, saveError: "" };
    });
  };

  const account = snapshot?.account;
  const queryValue = query == null ? "" : String(query);
  const queryTrimmed = queryValue.trim();
  const orderedPrices = useMemo(() => {
    if (!usageOrder.length) return prices;
    const indexOf = (model: string) => {
      const index = usageOrder.indexOf(model);
      return index >= 0 ? index : Number.MAX_SAFE_INTEGER;
    };
    return prices.slice().sort((a, b) => indexOf(String(a?.model ?? "")) - indexOf(String(b?.model ?? "")));
  }, [prices, usageOrder]);
  const filteredPrices = useMemo(() => {
    const q = queryTrimmed.toLowerCase();
    return q
      ? orderedPrices.filter((item) => String(item?.model ?? "").toLowerCase().indexOf(q) >= 0)
      : orderedPrices;
  }, [orderedPrices, queryTrimmed]);
  const canAdd = validPricingModel(queryTrimmed) && !prices.some((item) => item?.model === queryTrimmed);

  const renderEditor = () => {
    if (!editor || !validation) return null;
    const tz = displayTimeZone();
    const rateField = (prefix: "offpeak" | "peak", values: string[], checks: any[]) =>
      PRICING_RATE_KEYS.map((_key, index) => {
        const check = checks[index] || { ok: true, error: "" };
        return (
          <label className="field" key={`${prefix}-${index}`}>
            <span>{PRICING_RATE_LABELS[index]}</span>
            <input
              type="text"
              inputMode="decimal"
              className={check.ok ? "" : "invalid"}
              value={values[index] == null ? "" : values[index]}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => updateEditorRate(prefix, index, event.target.value)}
            />
            <span className="field-error">{check.ok ? "" : check.error}</span>
          </label>
        );
      });

    const historyItems = editor.history.map((version: any, index: number) => {
      const v = version && typeof version === "object" ? version : {};
      const rates = v.rates && typeof v.rates === "object" ? v.rates : {};
      const offPeak = PRICING_RATE_KEYS.map(
        (key, i) => `${PRICING_RATE_LABELS[i]} ¥${rateText(rates[key])}`
      ).join(" · ");
      let peakHtml: React.ReactNode = <div className="history-line muted small">未启用峰价</div>;
      if (v.peak && typeof v.peak === "object") {
        const peak = v.peak;
        const peakRates = peak.rates && typeof peak.rates === "object" ? peak.rates : {};
        const peakLine = PRICING_RATE_KEYS.map(
          (key, i) => `${PRICING_RATE_LABELS[i]} ¥${rateText(peakRates[key])}`
        ).join(" · ");
        const windowsHtml = (Array.isArray(peak.windows) ? peak.windows : []).map((win: any, wi: number) => {
          const days = (Array.isArray(win?.weekdays) ? win.weekdays : [])
            .map((day: any) => WEEKDAY_NAMES[Number(day)] || String(day))
            .join(" / ");
          const start = minuteLabel(win?.startMinute != null ? win.startMinute : 0);
          const end = minuteLabel(win?.endMinute != null ? win.endMinute : 0);
          return (
            <div className="history-window" key={wi}>
              {days || "未选择星期"} · {start}–{end}
            </div>
          );
        });
        peakHtml = (
          <>
            <div className="history-line">
              <span className="history-label">峰价</span>
              <span>{peakLine}</span>
            </div>
            <div className="history-line">
              <span className="history-label">时区</span>
              <span className="mono">{peak.timeZone || "—"}</span>
            </div>
            {windowsHtml}
          </>
        );
      }
      return (
        <div className="history-item" key={index}>
          <div className="history-time">
            {fmtEffectiveAt(v.effectiveAt, tz)}
            {index === 0 ? <span className="badge accent"> 最新</span> : null}
          </div>
          <div className="history-line">
            <span className="history-label">谷价</span>
            <span>{offPeak}</span>
          </div>
          {peakHtml}
        </div>
      );
    });

    return (
      <div className="card pricing-editor">
        <div className="pricing-editor-head">
          <button
            type="button"
            className="ghost small-btn"
            onClick={() => setEditor(null)}
          >
            ← 返回列表
          </button>
          <h2 className="pricing-editor-title">{editor.model}</h2>
        </div>
        <div className="pricing-group">
          <div className="pricing-group-head">
            <h3>谷价</h3>
            <span className="muted small">单位：人民币／百万 Token</span>
          </div>
          <div className="rate-grid">{rateField("offpeak", editor.rates, validation.rates)}</div>
        </div>
        <label className="switch peak-toggle">
          <input
            type="checkbox"
            checked={editor.peakEnabled}
            onChange={(event) =>
              setEditor((ed) =>
                ed ? { ...ed, peakEnabled: event.target.checked, saveError: "" } : ed
              )
            }
          />
          <span>启用峰价</span>
        </label>
        {editor.peakEnabled ? (
          <div className="pricing-group peak-group">
            <div className="pricing-group-head">
              <h3>峰价</h3>
              <span className="muted small">单位：人民币／百万 Token</span>
            </div>
            <div className="rate-grid">{rateField("peak", editor.peakRates, validation.peakRates)}</div>
            <label className="field">
              <span>IANA 时区（如 Asia/Shanghai）</span>
              <input
                type="text"
                className={validation.timeZone.ok ? "" : "invalid"}
                value={editor.peakTimeZone}
                placeholder="Asia/Shanghai"
                spellCheck={false}
                autoComplete="off"
                onChange={(event) =>
                  setEditor((ed) =>
                    ed ? { ...ed, peakTimeZone: event.target.value, saveError: "" } : ed
                  )
                }
              />
              <span className="field-error">
                {validation.timeZone.ok ? "" : validation.timeZone.error}
              </span>
            </label>
            <div className="pricing-windows">
              {editor.windows.map((win, index) => {
                const winCheck = validation.windows[index] || {
                  ok: true,
                  daysError: "",
                  startError: "",
                  endError: "",
                  timeError: "",
                };
                const errorParts = [
                  winCheck.daysError,
                  winCheck.startError,
                  winCheck.endError,
                  winCheck.timeError,
                ].filter(Boolean);
                return (
                  <div
                    className={`window-card${winCheck.ok ? "" : " invalid"}`}
                    key={index}
                  >
                    <div className="window-head">
                      <span className="window-title">峰价时段 {index + 1}</span>
                      {editor.windows.length > 1 ? (
                        <button
                          type="button"
                          className="ghost small-btn"
                          onClick={() => removeWindow(index)}
                        >
                          移除此时段
                        </button>
                      ) : null}
                    </div>
                    <div className="weekday-row">
                      {WEEKDAY_NAMES.map((name, day) => {
                        const activeDay = win.weekdays.indexOf(day) >= 0;
                        return (
                          <button
                            type="button"
                            key={day}
                            className={`weekday-btn${activeDay ? " active" : ""}`}
                            aria-pressed={activeDay ? "true" : "false"}
                            onClick={() => toggleWeekday(index, day)}
                          >
                            {name}
                          </button>
                        );
                      })}
                    </div>
                    <div className="window-time-row">
                      <label className="field">
                        <span>起始时间（HH:mm）</span>
                        <input
                          type="text"
                          className={
                            winCheck.startError || winCheck.timeError ? "invalid" : ""
                          }
                          value={win.start}
                          placeholder="09:00"
                          spellCheck={false}
                          autoComplete="off"
                          onChange={(event) => updateWindow(index, { start: event.target.value })}
                        />
                      </label>
                      <label className="field">
                        <span>结束时间（HH:mm，可填 24:00）</span>
                        <input
                          type="text"
                          className={winCheck.endError || winCheck.timeError ? "invalid" : ""}
                          value={win.end}
                          placeholder="18:00"
                          spellCheck={false}
                          autoComplete="off"
                          onChange={(event) => updateWindow(index, { end: event.target.value })}
                        />
                      </label>
                    </div>
                    <p className="field-error">{winCheck.ok ? "" : errorParts.join("；")}</p>
                  </div>
                );
              })}
            </div>
            <div className="row-actions">
              <button type="button" className="small-btn" onClick={addWindow}>
                添加峰价时段
              </button>
            </div>
          </div>
        ) : null}
        <div className="pricing-save-row">
          <button
            type="button"
            className="primary"
            disabled={editor.saving || !validation.ok}
            onClick={saveEditor}
          >
            {editor.saving ? "正在保存…" : "保存定价"}
          </button>
          {!validation.ok && validation.firstError ? (
            <p className="message err">{validation.firstError}</p>
          ) : null}
          {editor.saveError ? (
            <p className="message err">{`保存失败：${editor.saveError}`}</p>
          ) : null}
        </div>
        {editor.history.length ? (
          <details
            className="pricing-history"
            open={editor.historyOpen}
            onToggle={(event) =>
              setEditor((ed) =>
                ed ? { ...ed, historyOpen: (event.target as HTMLDetailsElement).open } : ed
              )
            }
          >
            <summary>
              定价历史 <span className="muted small">（共 {editor.history.length} 个版本）</span>
            </summary>
            <div className="history-list">{historyItems}</div>
          </details>
        ) : null}
      </div>
    );
  };

  const renderList = () => (
    <div className="ui-panel pricing-card">
      <div className="pricing-toolbar">
        <div className="pricing-search-wrap">
          <Icon name="search" size={14} />
          <input
            className="ui-input"
            type="text"
            placeholder="查找或输入模型标识"
            value={queryValue}
            spellCheck={false}
            autoComplete="off"
            aria-label="查找或输入模型标识"
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>
      </div>
      <div className="table-wrap">
        <table className="data-table pricing-table">
          <thead>
            <tr>
              <th className="model-cell">模型与生效状态</th>
              <th className="num">输入 (¥)</th>
              <th className="num">输出 (¥)</th>
              <th className="num">缓存读 (¥)</th>
              <th className="num">缓存写 (¥)</th>
              <th className="num">操作</th>
            </tr>
          </thead>
          <tbody>
            {!filteredPrices.length ? (
              <tr>
                <td colSpan={6} className="empty-state" style={{ padding: "36px 20px" }}>
                  {prices.length
                    ? "没有匹配的模型。"
                    : "暂无已定价或有用量的模型；输入模型标识即可新增定价。"}
                </td>
              </tr>
            ) : (
              filteredPrices.map((item) => {
                const model = String(item?.model ?? "");
                const latest =
                  item && Array.isArray(item.versions) && item.versions.length
                    ? item.versions[0]
                    : null;
                const priced = !!latest;
                const statusText = priced
                  ? `生效于 ${fmtEffectiveAt(latest.effectiveAt, displayTimeZone())}`
                  : "未定价 · ¥0";
                const base = pricingBaseRates(item);
                const dirty = inlineDirty[model];
                const invalid = inlineInvalid[model] || [];
                return (
                  <tr key={model}>
                    <td className="model-cell">
                      <button
                        type="button"
                        className="pricing-model-btn"
                        onClick={() => openEditor(model)}
                      >
                        <span className="pricing-model">{model}</span>
                        <span className="pricing-model-meta">
                          <span className={`pricing-status ${priced ? "priced" : "unpriced"}`}>
                            {statusText}
                          </span>
                          {latest && latest.peak ? (
                            <span className="pricing-peak-mark">· 含峰价</span>
                          ) : null}
                        </span>
                      </button>
                    </td>
                    {PRICING_RATE_KEYS.map((_key, index) => {
                      const value = dirty && dirty[index] != null ? dirty[index] : base[index];
                      const isDirty = !!dirty && dirty[index] != null && dirty[index] !== base[index];
                      const isZero = !isDirty && Number(value) === 0;
                      const isInvalid = invalid.indexOf(index) >= 0;
                      return (
                        <td className="num" key={index}>
                          <input
                            type="text"
                            className={`ledger-input${isDirty ? " dirty" : ""}${
                              isZero ? " is-zero" : ""
                            }${isInvalid ? " invalid" : ""}`}
                            value={value}
                            inputMode="decimal"
                            spellCheck={false}
                            autoComplete="off"
                            aria-label={`${model} ${PRICING_RATE_LABELS[index]}价格`}
                            onChange={(event) => {
                              const raw = event.target.value;
                              setInlineDirty((prev) => {
                                const values = (prev[model] || base.slice()).slice();
                                values[index] = raw;
                                const next = { ...prev };
                                if (values.some((entry, i) => entry !== base[i])) next[model] = values;
                                else delete next[model];
                                return next;
                              });
                              setInlineInvalid((prev) => {
                                if (!prev[model]) return prev;
                                const next = { ...prev };
                                const remaining = prev[model].filter((i) => i !== index);
                                if (remaining.length) next[model] = remaining;
                                else delete next[model];
                                return next;
                              });
                              setInlineError("");
                            }}
                          />
                        </td>
                      );
                    })}
                    <td className="actions">
                      <button
                        type="button"
                        className="small-btn"
                        onClick={() => openEditor(model)}
                      >
                        峰谷价与历史
                        <Icon name="chevron-right" size={13} />
                      </button>
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
      {canAdd ? (
        <div className="pricing-add-area">
          <div className="pricing-add">
            <button
              type="button"
              className="primary small-btn"
              onClick={() => openEditor(queryTrimmed)}
            >
              <Icon name="plus" size={13} />
              为此模型定价
            </button>
            <span className="muted small">新增：{queryTrimmed}</span>
          </div>
        </div>
      ) : null}
      {inlineDirtyCount > 0 || inlineSaving ? (
        <div className="pricing-save-bar">
          <span>
            共有 <strong>{inlineDirtyCount}</strong> 处未保存的单价修改
          </span>
          <span className="bar-actions">
            <button
              type="button"
              className="small-btn"
              disabled={inlineSaving}
              onClick={discardInline}
            >
              撤销
            </button>
            <button
              type="button"
              className="primary small-btn"
              disabled={inlineSaving}
              onClick={saveInline}
            >
              {inlineSaving ? "正在保存…" : "保存定价"}
            </button>
          </span>
          {inlineError ? <p className="pricing-inline-msg">{inlineError}</p> : null}
        </div>
      ) : null}
    </div>
  );

  let body: React.ReactNode;
  if (!snapshot) {
    body = (
      <div className="ui-panel">
        <div className="empty-state">
          <span className="spinner" />
          正在加载…
        </div>
      </div>
    );
  } else if (!account) {
    body = (
      <div className="ui-panel" style={{ backgroundImage: "var(--hero-glow)" }}>
        <div className="empty-state">
          <h3>登录后管理模型定价</h3>
          <p>按模型设置人民币单价（每百万 Token），支持可选峰价时段；首次定价会补算历史用量。</p>
          <div className="row-actions">
            <button className="primary" data-action="login" type="button">
              <Icon name="key" size={14} />
              浏览器登录
            </button>
            <button type="button" onClick={() => app.switchTab("settings")}>
              打开设置
            </button>
          </div>
        </div>
      </div>
    );
  } else if (error) {
    body = (
      <div className="banner err">
        <span>加载模型定价失败：{error}</span>
        <button className="small-btn" type="button" onClick={() => loadSettings(true)}>
          重试
        </button>
      </div>
    );
  } else if (!res) {
    body = (
      <div className="ui-panel">
        <div className="empty-state">
          <span className="spinner" />
          正在加载模型定价…
        </div>
      </div>
    );
  } else if (!res.ok) {
    if (res.reason === "not_logged_in") {
      body = (
        <div className="ui-panel" style={{ backgroundImage: "var(--hero-glow)" }}>
          <div className="empty-state">
            <h3>尚未登录</h3>
            <p>请先使用浏览器登录账号。</p>
          </div>
        </div>
      );
    } else if (res.reason === "expired") {
      body = (
        <div className="ui-panel" style={{ backgroundImage: "var(--hero-glow)" }}>
          <div className="empty-state">
            <h3>登录已失效</h3>
            <p>{res.error || "请重新登录后管理模型定价。"}</p>
          </div>
        </div>
      );
    } else {
      body = (
        <div className="banner err">
          <span>加载模型定价失败：{res.error || "未知错误"}</span>
          <button className="small-btn" type="button" onClick={() => loadSettings(true)}>
            重试
          </button>
        </div>
      );
    }
  } else {
    body = editor ? renderEditor() : renderList();
  }

  return (
    <>
      <PageHeader
        className="aa-page-header"
        title="模型定价"
        actions={
          <div className="controls">
            <button className="ghost" type="button" onClick={() => loadSettings(true)}>
              <Icon name="refresh" size={13.5} />
              刷新
            </button>
          </div>
        }
      />
      {loading && res ? (
        <p className="muted small">
          <span className="spinner" />
          正在刷新…
        </p>
      ) : null}
      {body}
    </>
  );
}
