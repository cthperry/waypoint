namespace Waypoint.Core.Tests;

public class PaneNavigatorTests
{
    [Fact]
    public void Back_forward_and_up_follow_history()
    {
        using var tmp = new TempDir();
        var a = tmp.Dir("a");
        var b = Directory.CreateDirectory(Path.Combine(a, "b")).FullName;

        var nav = new PaneNavigator(tmp.Path);
        Assert.False(nav.CanGoBack);

        Assert.True(nav.NavigateTo(b));
        Assert.True(nav.GoUp());
        Assert.True(PathUtils.AreSame(a, nav.CurrentPath));

        Assert.True(nav.GoBack());
        Assert.True(PathUtils.AreSame(b, nav.CurrentPath));
        Assert.True(nav.CanGoForward);

        Assert.True(nav.GoForward());
        Assert.True(PathUtils.AreSame(a, nav.CurrentPath));
    }

    [Fact]
    public void Navigating_to_the_same_path_does_nothing()
    {
        using var tmp = new TempDir();
        var nav = new PaneNavigator(tmp.Path);
        Assert.False(nav.NavigateTo(tmp.Path + Path.DirectorySeparatorChar));
        Assert.False(nav.CanGoBack);
    }

    [Fact]
    public void New_navigation_clears_forward_history()
    {
        using var tmp = new TempDir();
        var a = tmp.Dir("a");
        var c = tmp.Dir("c");
        var nav = new PaneNavigator(tmp.Path);
        nav.NavigateTo(a);
        nav.GoBack();
        nav.NavigateTo(c);
        Assert.False(nav.CanGoForward);
    }

    [Fact]
    public void Breadcrumbs_run_from_root_to_current_folder()
    {
        using var tmp = new TempDir();
        var b = Directory.CreateDirectory(Path.Combine(tmp.Path, "a", "b")).FullName;

        var crumbs = PathUtils.GetBreadcrumbs(b);

        Assert.Equal("b", crumbs[^1].Label);
        Assert.Equal("a", crumbs[^2].Label);
        Assert.True(PathUtils.AreSame(b, crumbs[^1].Path));
        Assert.Null(PathUtils.GetParent(crumbs[0].Path));
    }
}

public class PathUtilsTests
{
    [Fact]
    public void Unique_name_adds_copy_suffix_before_the_extension()
    {
        using var tmp = new TempDir();
        tmp.File("a.txt");
        Assert.Equal("a - 複本.txt", PathUtils.UniqueName(tmp.Path, "a.txt", isDirectory: false));
        tmp.File("a - 複本.txt");
        Assert.Equal("a - 複本 (2).txt", PathUtils.UniqueName(tmp.Path, "a.txt", isDirectory: false));
        Assert.Equal("new.txt", PathUtils.UniqueName(tmp.Path, "new.txt", isDirectory: false));
    }

    [Fact]
    public void Same_or_inside_detects_nested_paths_only()
    {
        using var tmp = new TempDir();
        var a = tmp.Dir("a");
        var ab = Directory.CreateDirectory(Path.Combine(a, "b")).FullName;
        var abc = tmp.Dir("abc");

        Assert.True(PathUtils.IsSameOrInside(ab, a));
        Assert.True(PathUtils.IsSameOrInside(a, a));
        Assert.False(PathUtils.IsSameOrInside(abc, a));
    }
}
