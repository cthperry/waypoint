using System.Text.RegularExpressions;

namespace Waypoint.Core;

public enum CaseMode
{
    Keep,
    Lower,
    Upper,
}

/// <summary>批次改名規則。只改主檔名，副檔名維持不變（資料夾則改整個名稱）。</summary>
public sealed record RenameRules
{
    public string Find { get; init; } = string.Empty;
    public string Replace { get; init; } = string.Empty;
    public bool UseRegex { get; init; }
    public string Prefix { get; init; } = string.Empty;
    public string Suffix { get; init; } = string.Empty;
    public bool AddNumber { get; init; }
    public int StartNumber { get; init; } = 1;
    public int NumberWidth { get; init; } = 3;
    public string NumberSeparator { get; init; } = "_";
    public CaseMode Case { get; init; } = CaseMode.Keep;
}

public sealed record RenamePlanItem(string Directory, string OldName, string NewName, string? Problem)
{
    public bool Changed => !string.Equals(OldName, NewName, StringComparison.Ordinal);
    public string OldPath => Path.Combine(Directory, OldName);
    public string NewPath => Path.Combine(Directory, NewName);
}

public sealed record RenamePlan(IReadOnlyList<RenamePlanItem> Items)
{
    public int ChangedCount => Items.Count(i => i.Changed);
    public bool HasProblems => Items.Any(i => i.Problem is not null);
    public bool CanApply => ChangedCount > 0 && !HasProblems;
}

/// <summary>已完成的改名紀錄，用來復原。</summary>
public sealed record RenameJournal(IReadOnlyList<RenamePlanItem> Applied);

public static class BatchRenamePlanner
{
    private static readonly char[] InvalidChars = Path.GetInvalidFileNameChars();

    private static StringComparer NameComparer => OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;

    /// <summary>依規則算出每個項目的新名稱，並標出空白、非法字元、重複或與現有檔案同名的問題。</summary>
    public static RenamePlan Plan(IReadOnlyList<string> paths, RenameRules rules)
    {
        Regex? regex = null;
        string? ruleProblem = null;
        if (rules.UseRegex && rules.Find.Length > 0)
        {
            try
            {
                regex = new Regex(rules.Find, RegexOptions.CultureInvariant, TimeSpan.FromMilliseconds(200));
            }
            catch (ArgumentException)
            {
                ruleProblem = "規則運算式格式不正確";
            }
        }

        var items = new List<RenamePlanItem>(paths.Count);
        for (int i = 0; i < paths.Count; i++)
        {
            var full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(paths[i]));
            var dir = Path.GetDirectoryName(full) ?? string.Empty;
            var oldName = Path.GetFileName(full);
            bool isDirectory = Directory.Exists(full);
            var stem = isDirectory ? oldName : Path.GetFileNameWithoutExtension(oldName);
            var ext = isDirectory ? string.Empty : Path.GetExtension(oldName);

            string? itemProblem = ruleProblem;
            if (ruleProblem is null && rules.Find.Length > 0)
            {
                try
                {
                    stem = regex is not null
                        ? regex.Replace(stem, rules.Replace)
                        : stem.Replace(rules.Find, rules.Replace, StringComparison.Ordinal);
                }
                catch (RegexMatchTimeoutException)
                {
                    itemProblem = "規則運算式執行逾時，請簡化規則";
                }
            }

            stem = rules.Case switch
            {
                CaseMode.Lower => stem.ToLowerInvariant(),
                CaseMode.Upper => stem.ToUpperInvariant(),
                _ => stem,
            };

            stem = rules.Prefix + stem + rules.Suffix;
            if (rules.AddNumber)
            {
                var number = (rules.StartNumber + i).ToString().PadLeft(Math.Max(1, rules.NumberWidth), '0');
                stem = stem + rules.NumberSeparator + number;
            }

            var newName = stem + ext;
            items.Add(new RenamePlanItem(dir, oldName, newName, itemProblem));
        }

        return new RenamePlan(Validate(items));
    }

    private static readonly HashSet<string> ReservedNames = new(
        new[] { "CON", "PRN", "AUX", "NUL" }
            .Concat(Enumerable.Range(1, 9).Select(n => $"COM{n}"))
            .Concat(Enumerable.Range(1, 9).Select(n => $"LPT{n}"))
            .Concat(["COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³"]),
        StringComparer.OrdinalIgnoreCase);

    /// <summary>Windows 保留的裝置名稱（CON、NUL、COM1 等），不論後面接什麼副檔名都不能用。</summary>
    internal static bool IsReservedDeviceName(string name)
    {
        var dot = name.IndexOf('.');
        var stem = (dot >= 0 ? name[..dot] : name).TrimEnd(' ');
        return ReservedNames.Contains(stem);
    }

    private static List<RenamePlanItem> Validate(List<RenamePlanItem> items)
    {
        var comparer = NameComparer;
        var batchOld = new HashSet<string>(items.Select(i => i.OldPath), comparer);
        var newCounts = items.GroupBy(i => i.NewPath, comparer).ToDictionary(g => g.Key, g => g.Count(), comparer);

        return items.Select(item =>
        {
            if (item.Problem is not null) return item;
            string? problem = null;
            var trimmed = item.NewName.Trim();
            if (trimmed.Length == 0 || trimmed is "." or "..")
                problem = "名稱不能空白";
            else if (item.NewName.IndexOfAny(InvalidChars) >= 0)
                problem = "含有不允許的字元";
            else if (item.NewName.EndsWith('.') || item.NewName.EndsWith(' '))
                problem = "名稱結尾不能是句點或空白";
            else if (IsReservedDeviceName(item.NewName))
                problem = "是 Windows 保留的裝置名稱";
            else if (newCounts[item.NewPath] > 1)
                problem = "與其他新名稱重複";
            else if (item.Changed
                     && !comparer.Equals(item.OldPath, item.NewPath)
                     && PathUtils.Exists(item.NewPath)
                     && !batchOld.Contains(item.NewPath))
                problem = "與現有項目同名";
            return problem is null ? item : item with { Problem = problem };
        }).ToList();
    }
}

public static class BatchRenamer
{
    /// <summary>執行改名。先全部改成暫時名稱再改成新名稱，所以互換名稱（a→b、b→a）也能成功；中途失敗會全部還原。</summary>
    public static RenameJournal Apply(RenamePlan plan)
    {
        if (!plan.CanApply) throw new InvalidOperationException("改名計畫有問題或沒有變更，不能套用。");
        var changed = plan.Items.Where(i => i.Changed).ToList();
        Execute(changed.Select(i => (i.OldPath, i.NewPath)).ToList());
        return new RenameJournal(changed);
    }

    /// <summary>把上一次的改名換回原名。</summary>
    public static void Undo(RenameJournal journal)
    {
        Execute(journal.Applied.Select(i => (i.NewPath, i.OldPath)).ToList());
    }

    private static void Execute(List<(string From, string To)> moves)
    {
        var staged = new List<(string Temp, string From, string To)>();
        var finished = new List<(string Temp, string From, string To)>();
        try
        {
            foreach (var (from, to) in moves)
            {
                var temp = Path.Combine(Path.GetDirectoryName(from)!, ".wp-rename-" + Guid.NewGuid().ToString("N"));
                Move(from, temp);
                staged.Add((temp, from, to));
            }
            foreach (var entry in staged)
            {
                Move(entry.Temp, entry.To);
                finished.Add(entry);
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            foreach (var entry in finished) TryMove(entry.To, entry.Temp);
            foreach (var entry in staged) TryMove(entry.Temp, entry.From);
            throw;
        }
    }

    private static void Move(string from, string to)
    {
        if (Directory.Exists(from)) Directory.Move(from, to);
        else File.Move(from, to);
    }

    private static void TryMove(string from, string to)
    {
        try
        {
            if (PathUtils.Exists(from)) Move(from, to);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
        }
    }
}
