import { isArchiveName } from "../lib/preview";
import { previewApi } from "../previewApi";
import type { PaneHandle } from "./Pane";

/** 解壓縮到另一側：把選取的 ZIP 解到另一側資料夾中，以壓縮檔名稱建立新資料夾。 */
export async function extractToOther(source: PaneHandle, target: PaneHandle, report: (text: string) => void) {
  const archives = source.selectedPaths().filter((p) => isArchiveName(p));
  if (archives.length === 0) {
    source.showStatus("請先選取 ZIP 壓縮檔");
    return;
  }
  const done: string[] = [];
  for (const archive of archives) {
    report(`解壓縮中…（${done.length + 1}/${archives.length}）`);
    try {
      done.push(await previewApi.extractArchive(archive, target.path()));
    } catch (e) {
      report(`解壓縮失敗：${(e as Error).message}`);
      await target.refresh();
      return;
    }
  }
  report(done.length === 1 ? `已解壓縮到「${done[0]}」` : `已解壓縮 ${done.length} 個壓縮檔`);
  await target.refresh();
}
