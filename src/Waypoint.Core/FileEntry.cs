namespace Waypoint.Core;

/// <summary>資料夾清單中的一個項目（檔案或資料夾）。</summary>
public sealed record FileEntry(string Name, string FullPath, bool IsDirectory, long? Size, DateTime LastWriteTime)
{
    public string Extension => IsDirectory ? string.Empty : Path.GetExtension(Name);
}
