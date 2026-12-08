namespace Waypoint.Core;

public enum PaneSide
{
    Left,
    Right,
}

/// <summary>一個分頁：左右兩個窗格各自的瀏覽狀態，以及目前作用中的是哪一側。</summary>
public sealed class DualPaneTab
{
    public DualPaneTab(string leftPath, string rightPath)
    {
        Left = new PaneNavigator(leftPath);
        Right = new PaneNavigator(rightPath);
    }

    public PaneNavigator Left { get; }
    public PaneNavigator Right { get; }
    public PaneSide ActiveSide { get; set; } = PaneSide.Left;

    public PaneNavigator Active => ActiveSide == PaneSide.Left ? Left : Right;
    public PaneNavigator Inactive => ActiveSide == PaneSide.Left ? Right : Left;

    /// <summary>分頁標題：作用中窗格的資料夾名稱。</summary>
    public string Title => DisplayName(Active.CurrentPath);

    public static string DisplayName(string path)
    {
        var name = Path.GetFileName(Path.TrimEndingDirectorySeparator(path));
        return string.IsNullOrEmpty(name) ? path : name;
    }

    public TabSnapshot ToSnapshot() => new(Left.CurrentPath, Right.CurrentPath, ActiveSide);

    /// <summary>從儲存的狀態還原；資料夾已不存在時改用 fallbackPath。</summary>
    public static DualPaneTab FromSnapshot(TabSnapshot snapshot, string fallbackPath)
    {
        string Usable(string? path) => !string.IsNullOrWhiteSpace(path) && Directory.Exists(path) ? path : fallbackPath;
        return new DualPaneTab(Usable(snapshot.Left), Usable(snapshot.Right)) { ActiveSide = snapshot.ActiveSide };
    }
}

public sealed record TabSnapshot(string Left, string Right, PaneSide ActiveSide);

public sealed record SessionSnapshot(IReadOnlyList<TabSnapshot> Tabs, int SelectedIndex);
