using System.Text.RegularExpressions;

namespace Waypoint.Core;

/// <summary>即時篩選：一般文字為「包含」比對；含 * 或 ? 時視為萬用字元，比對整個檔名。</summary>
public static class EntryFilter
{
    public static IEnumerable<FileEntry> Apply(IEnumerable<FileEntry> entries, string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return entries;
        var query = text.Trim();

        if (query.IndexOfAny(['*', '?']) >= 0)
        {
            var pattern = "^" + Regex.Escape(query).Replace(@"\*", ".*").Replace(@"\?", ".") + "$";
            var regex = new Regex(pattern, RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
            return entries.Where(e => regex.IsMatch(e.Name));
        }

        return entries.Where(e => e.Name.Contains(query, StringComparison.OrdinalIgnoreCase));
    }
}
