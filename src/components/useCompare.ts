import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { compareApi, nextTaskId } from "../compareApi";
import {
  buildMarks,
  progressText,
  type CompareOptions,
  type CompareProgress,
  type CompareReport,
  type CompareSide,
  type RowMark,
} from "../lib/compare";
import { samePath } from "../lib/navigator";

export interface CompareSession {
  tabId: number;
  left: string;
  right: string;
  options: CompareOptions;
  report: CompareReport | null;
  /** 進行中的背景作業編號。 */
  taskId: number | null;
  progress: CompareProgress | null;
  error: string | null;
  diffOnly: boolean;
}

export interface CompareController {
  session: CompareSession | null;
  /** 這個分頁、這一側的列標示；不在比對中時為 null。 */
  marksFor: (tabId: number, side: CompareSide) => ReadonlyMap<string, RowMark> | null;
  diffOnlyFor: (tabId: number) => boolean;
  progressLabel: string;
  start: (tabId: number, left: string, right: string) => void;
  stop: () => void;
  cancel: () => void;
  setOptions: (patch: Partial<CompareOptions>) => void;
  setDiffOnly: (on: boolean) => void;
  /**
   * 窗格讀取了資料夾（瀏覽或重新整理）。路徑沒變就重新比對；換了資料夾時，
   * followOther 為 true（同步瀏覽中）就用新的路徑重新比對，否則結束比對。
   */
  notifyPathChange: (tabId: number, side: CompareSide, path: string, followOther: boolean) => void;
}

const REFRESH_DELAY = 350;

/** 資料夾比對模式的狀態：一次只比對一個分頁的左右兩側。 */
export function useCompare(): CompareController {
  const [session, setSession] = useState<CompareSession | null>(null);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  /** 上次用的選項，結束比對後再開也沿用。 */
  const last = useRef<{ options: CompareOptions; diffOnly: boolean }>({
    options: { recursive: false, content: false },
    diffOnly: false,
  });

  useEffect(() => {
    const unlisten = compareApi.onCompareProgress((id, progress) => {
      setSession((s) => (s && s.taskId === id ? { ...s, progress } : s));
    });
    return () => {
      void unlisten.then((f) => f());
    };
  }, []);

  const clearTimer = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };

  const run = useCallback((base: Omit<CompareSession, "taskId" | "progress" | "error" | "report"> & { report?: CompareReport | null }) => {
    const previous = sessionRef.current?.taskId;
    if (previous != null) void compareApi.cancelTask(previous).catch(() => {});
    const taskId = nextTaskId();
    const next: CompareSession = { report: null, ...base, taskId, progress: null, error: null };
    sessionRef.current = next;
    setSession(next);
    compareApi
      .compareFolders(taskId, base.left, base.right, base.options)
      .then((report) => setSession((s) => (s && s.taskId === taskId ? { ...s, report, taskId: null, progress: null } : s)))
      .catch((e: Error) =>
        setSession((s) => (s && s.taskId === taskId ? { ...s, taskId: null, progress: null, error: e.message } : s)),
      );
  }, []);

  const start = useCallback(
    (tabId: number, left: string, right: string) => {
      clearTimer();
      run({ tabId, left, right, ...last.current });
    },
    [run],
  );

  const stop = useCallback(() => {
    clearTimer();
    const id = sessionRef.current?.taskId;
    if (id != null) void compareApi.cancelTask(id).catch(() => {});
    sessionRef.current = null;
    setSession(null);
  }, []);

  const cancel = useCallback(() => {
    const s = sessionRef.current;
    if (s?.taskId != null) void compareApi.cancelTask(s.taskId).catch(() => {});
  }, []);

  const setOptions = useCallback(
    (patch: Partial<CompareOptions>) => {
      const s = sessionRef.current;
      if (!s) return;
      const options = { ...s.options, ...patch };
      last.current = { ...last.current, options };
      run({ ...s, options });
    },
    [run],
  );

  const setDiffOnly = useCallback((on: boolean) => {
    last.current = { ...last.current, diffOnly: on };
    setSession((s) => (s ? { ...s, diffOnly: on } : s));
  }, []);

  const notifyPathChange = useCallback(
    (tabId: number, side: CompareSide, path: string, followOther: boolean) => {
      const s = sessionRef.current;
      if (!s || s.tabId !== tabId) return;
      const moved = !samePath(s[side], path);
      if (moved && !followOther) {
        stop();
        return;
      }
      const updated = { ...s, [side]: path };
      sessionRef.current = updated;
      // 同步瀏覽時兩側會接連換資料夾，稍等一下再一起比對；保留舊結果避免畫面閃爍。
      clearTimer();
      timer.current = setTimeout(() => {
        const latest = sessionRef.current;
        if (latest && latest.tabId === tabId) run({ ...latest, report: moved ? null : latest.report });
      }, REFRESH_DELAY);
    },
    [run, stop],
  );

  useEffect(() => clearTimer, []);

  const leftMarks = useMemo(() => (session?.report ? buildMarks(session.report, "left") : null), [session?.report]);
  const rightMarks = useMemo(() => (session?.report ? buildMarks(session.report, "right") : null), [session?.report]);

  const marksFor = useCallback(
    (tabId: number, side: CompareSide) => (session?.tabId === tabId ? (side === "left" ? leftMarks : rightMarks) : null),
    [session?.tabId, leftMarks, rightMarks],
  );
  const diffOnlyFor = useCallback((tabId: number) => !!session && session.tabId === tabId && session.diffOnly, [session]);

  return {
    session,
    marksFor,
    diffOnlyFor,
    progressLabel: session?.taskId != null ? progressText(session.progress) : "",
    start,
    stop,
    cancel,
    setOptions,
    setDiffOnly,
    notifyPathChange,
  };
}
