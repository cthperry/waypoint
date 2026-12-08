namespace Waypoint.Core;

public sealed record Breadcrumb(string Label, string Path);

public static class PathUtils
{
    /// <summary>上一層資料夾；已在磁碟根目錄時回傳 null。</summary>
    public static string? GetParent(string path)
    {
        var full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        return Directory.GetParent(full)?.FullName;
    }

    /// <summary>路徑列用的麵包屑，從根目錄排到目前資料夾。</summary>
    public static IReadOnlyList<Breadcrumb> GetBreadcrumbs(string path)
    {
        var list = new List<Breadcrumb>();
        for (var dir = new DirectoryInfo(Path.TrimEndingDirectorySeparator(Path.GetFullPath(path))); dir is not null; dir = dir.Parent)
        {
            list.Add(new Breadcrumb(dir.Parent is null ? dir.FullName : dir.Name, dir.FullName));
        }
        list.Reverse();
        return list;
    }

    public static bool AreSame(string a, string b)
    {
        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        return string.Equals(
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(a)),
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(b)),
            comparison);
    }

    /// <summary>目的地已有同名項目時，產生「名稱 - 複本」、「名稱 - 複本 (2)」…這類不重複的名稱。</summary>
    public static string UniqueName(string directory, string name, bool isDirectory)
    {
        if (!Exists(Path.Combine(directory, name))) return name;
        var stem = isDirectory ? name : Path.GetFileNameWithoutExtension(name);
        var ext = isDirectory ? string.Empty : Path.GetExtension(name);
        var candidate = $"{stem} - 複本{ext}";
        for (int n = 2; Exists(Path.Combine(directory, candidate)); n++)
        {
            candidate = $"{stem} - 複本 ({n}){ext}";
        }
        return candidate;
    }

    public static bool Exists(string path) => File.Exists(path) || Directory.Exists(path);

    /// <summary>child 是否等於 parent 或位於 parent 之下。</summary>
    public static bool IsSameOrInside(string child, string parent)
    {
        var c = Path.TrimEndingDirectorySeparator(Path.GetFullPath(child));
        var p = Path.TrimEndingDirectorySeparator(Path.GetFullPath(parent));
        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        return string.Equals(c, p, comparison) || c.StartsWith(p + Path.DirectorySeparatorChar, comparison);
    }
}
