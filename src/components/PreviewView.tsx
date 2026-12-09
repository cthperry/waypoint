import { useEffect, useMemo, useState } from "react";
import { formatDate, formatSize, typeLabel } from "../lib/format";
import { baseName, countLines, lineNumbers } from "../lib/preview";
import { assetUrl, previewApi, type PreviewData } from "../previewApi";
import "./preview.css";

interface Props {
  /** 要預覽的路徑；null 表示沒有項目。 */
  path: string | null;
  /** 延遲多久才讀取（毫秒），快速移動游標時避免一直讀檔。 */
  delay?: number;
}

type State = { status: "idle" } | { status: "loading" } | { status: "ok"; data: PreviewData } | { status: "error"; message: string };

/** 預覽內容：依類型顯示圖片、文字、PDF、影音、壓縮檔清單、資料夾統計或基本資料。 */
export function PreviewView({ path, delay = 0 }: Props) {
  const [state, setState] = useState<State>({ status: "idle" });

  useEffect(() => {
    if (!path) {
      setState({ status: "idle" });
      return;
    }
    let cancelled = false;
    setState((s) => (s.status === "ok" && s.data.path === path ? s : { status: "loading" }));
    const timer = setTimeout(() => {
      previewApi.preview(path).then(
        (data) => !cancelled && setState({ status: "ok", data }),
        (e) => !cancelled && setState({ status: "error", message: (e as Error).message }),
      );
    }, delay);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [path, delay]);

  if (!path || state.status === "idle") return <div className="preview-empty">沒有選取項目</div>;
  if (state.status === "loading")
    return (
      <div className="preview">
        <PreviewHeader name={baseName(path)} />
        <div className="preview-empty">讀取中…</div>
      </div>
    );
  if (state.status === "error")
    return (
      <div className="preview">
        <PreviewHeader name={baseName(path)} />
        <div className="preview-empty notice">無法預覽：{state.message}</div>
      </div>
    );
  return <PreviewBody data={state.data} />;
}

function PreviewHeader({ name, meta }: { name: string; meta?: string }) {
  return (
    <div className="preview-header">
      <div className="preview-name" title={name}>
        {name}
      </div>
      {meta && <div className="preview-meta">{meta}</div>}
    </div>
  );
}

function metaLine(data: PreviewData, extra?: string) {
  const parts = [typeLabel(data.name, data.isDir)];
  if (data.size != null) parts.push(formatSize(data.size));
  if (data.modified != null) parts.push(`修改於 ${formatDate(data.modified)}`);
  if (data.inArchive) parts.push("壓縮檔內");
  if (extra) parts.push(extra);
  return parts.join("・");
}

function PreviewBody({ data }: { data: PreviewData }) {
  const c = data.content;
  switch (c.kind) {
    case "image":
      return (
        <div className="preview">
          <ImagePreview key={c.src} data={data} src={c.src} />
        </div>
      );
    case "pdf":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data)} />
          <iframe key={c.src} className="preview-frame" src={assetUrl(c.src)} title={data.name} />
        </div>
      );
    case "audio":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data)} />
          <div className="preview-media">
            <audio key={c.src} src={assetUrl(c.src)} controls />
          </div>
        </div>
      );
    case "video":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data)} />
          <div className="preview-media">
            <video key={c.src} src={assetUrl(c.src)} controls />
          </div>
        </div>
      );
    case "text":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data, c.encoding)} />
          <TextPreview text={c.text} />
          {c.truncated && <div className="preview-note">檔案較大，只顯示開頭 256 KB</div>}
        </div>
      );
    case "archive":
      return (
        <div className="preview">
          <PreviewHeader
            name={data.name}
            meta={metaLine(
              data,
              `${c.totalEntries} 個項目，解壓縮後 ${formatSize(c.totalSize)}（壓縮後 ${formatSize(c.totalCompressed)}）`,
            )}
          />
          <div className="preview-table-wrap">
            <table className="preview-table">
              <thead>
                <tr>
                  <th>名稱</th>
                  <th className="num">大小</th>
                  <th className="num">壓縮後</th>
                  <th>修改日期</th>
                </tr>
              </thead>
              <tbody>
                {c.entries.map((e, i) => (
                  <tr key={i}>
                    <td className={e.isDir ? "dir" : undefined}>{e.isDir ? `${e.name}/` : e.name}</td>
                    <td className="num">{e.isDir ? "" : formatSize(e.size)}</td>
                    <td className="num">{e.isDir ? "" : formatSize(e.compressedSize)}</td>
                    <td>{formatDate(e.modified)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {c.truncated && <div className="preview-note">只列出前 {c.entries.length} 個項目</div>}
          <div className="preview-note">按 Enter 可像資料夾一樣進入瀏覽</div>
        </div>
      );
    case "folder":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data)} />
          <InfoTable
            rows={[
              ["內容", `${c.folders} 個資料夾、${c.files} 個檔案${c.truncated ? "（項目太多，只計算一部分）" : ""}`],
              ["檔案合計", `${formatSize(c.totalSize)}（不含子資料夾內容）`],
              ["修改日期", formatDate(data.modified)],
              ["建立日期", formatDate(data.created)],
              ["位置", data.path],
            ]}
          />
        </div>
      );
    case "none":
      return (
        <div className="preview">
          <PreviewHeader name={data.name} meta={metaLine(data)} />
          <InfoTable
            rows={[
              ["類型", typeLabel(data.name, data.isDir)],
              ["大小", data.size != null ? `${formatSize(data.size)}（${data.size.toLocaleString("zh-TW")} 位元組）` : ""],
              ["修改日期", formatDate(data.modified)],
              ["建立日期", formatDate(data.created)],
              ["位置", data.path],
            ]}
          />
          <div className="preview-note">{c.reason ?? "這種類型的檔案無法預覽內容"}</div>
        </div>
      );
  }
}

function ImagePreview({ data, src }: { data: PreviewData; src: string }) {
  const [dims, setDims] = useState<string | undefined>();
  const [failed, setFailed] = useState(false);
  return (
    <>
      <PreviewHeader name={data.name} meta={metaLine(data, dims)} />
      {failed ? (
        <div className="preview-empty notice">無法顯示這張圖片</div>
      ) : (
        <div className="preview-image">
          <img
            src={assetUrl(src)}
            alt={data.name}
            onLoad={(e) => setDims(`${e.currentTarget.naturalWidth} × ${e.currentTarget.naturalHeight}`)}
            onError={() => setFailed(true)}
          />
        </div>
      )}
    </>
  );
}

function TextPreview({ text }: { text: string }) {
  const gutter = useMemo(() => lineNumbers(countLines(text)), [text]);
  return (
    <div className="preview-text">
      <pre className="gutter" aria-hidden>
        {gutter}
      </pre>
      <pre className="code">{text}</pre>
    </div>
  );
}

function InfoTable({ rows }: { rows: [string, string][] }) {
  return (
    <table className="preview-info">
      <tbody>
        {rows
          .filter(([, v]) => v)
          .map(([k, v]) => (
            <tr key={k}>
              <th>{k}</th>
              <td>{v}</td>
            </tr>
          ))}
      </tbody>
    </table>
  );
}
