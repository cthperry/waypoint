using Waypoint.Core;

namespace Waypoint.App;

/// <summary>清單列顯示用的包裝：圖示、大小與日期文字。</summary>
public sealed class FileItem
{
    private const string FolderGlyph = "";
    private const string FileGlyph = "";

    public FileItem(FileEntry entry)
    {
        Entry = entry;
    }

    public FileEntry Entry { get; }
    public string Name => Entry.Name;
    public string Glyph => Entry.IsDirectory ? FolderGlyph : FileGlyph;
    public string SizeText => Entry.IsDirectory ? string.Empty : SizeFormatter.Format(Entry.Size ?? 0);
    public string DateText => Entry.LastWriteTime.ToString("yyyy-MM-dd HH:mm");
}
