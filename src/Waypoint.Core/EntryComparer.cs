namespace Waypoint.Core;

/// <summary>資料夾在前，同類型依自然排序比較名稱。</summary>
public sealed class EntryComparer : IComparer<FileEntry>
{
    public static readonly EntryComparer Instance = new();

    public int Compare(FileEntry? x, FileEntry? y)
    {
        if (ReferenceEquals(x, y)) return 0;
        if (x is null) return -1;
        if (y is null) return 1;
        if (x.IsDirectory != y.IsDirectory) return x.IsDirectory ? -1 : 1;
        return NaturalStringComparer.Instance.Compare(x.Name, y.Name);
    }
}
