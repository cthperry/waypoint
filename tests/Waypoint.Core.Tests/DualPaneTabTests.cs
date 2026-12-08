namespace Waypoint.Core.Tests;

public class DualPaneTabTests
{
    [Fact]
    public void Title_follows_the_active_pane()
    {
        using var tmp = new TempDir();
        var reports = tmp.Dir("報告");
        var photos = tmp.Dir("照片匯入");

        var tab = new DualPaneTab(reports, photos);
        Assert.Equal("報告", tab.Title);

        tab.ActiveSide = PaneSide.Right;
        Assert.Equal("照片匯入", tab.Title);
        Assert.Same(tab.Left, tab.Inactive);
    }

    [Fact]
    public void Root_path_uses_the_path_as_its_name()
    {
        var root = Path.GetPathRoot(Path.GetTempPath())!;
        Assert.Equal(root, DualPaneTab.DisplayName(root));
    }

    [Fact]
    public void Snapshot_round_trips_and_falls_back_for_missing_folders()
    {
        using var tmp = new TempDir();
        var a = tmp.Dir("a");
        var gone = Path.Combine(tmp.Path, "gone");

        var restored = DualPaneTab.FromSnapshot(new TabSnapshot(a, gone, PaneSide.Right), tmp.Path);

        Assert.True(PathUtils.AreSame(a, restored.Left.CurrentPath));
        Assert.True(PathUtils.AreSame(tmp.Path, restored.Right.CurrentPath));
        Assert.Equal(PaneSide.Right, restored.ActiveSide);
        Assert.Equal(PaneSide.Right, restored.ToSnapshot().ActiveSide);
    }
}
