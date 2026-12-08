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
}
