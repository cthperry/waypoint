namespace Waypoint.Core.Tests;

public class SessionStoreTests
{
    [Fact]
    public void Saves_and_loads_tabs()
    {
        using var tmp = new TempDir();
        var store = new SessionStore(Path.Combine(tmp.Path, "sub", "session.json"));
        var session = new SessionSnapshot(
            [new TabSnapshot("C:\\a", "C:\\b", PaneSide.Left), new TabSnapshot("D:\\x", "D:\\y", PaneSide.Right)],
            SelectedIndex: 1);

        store.Save(session);
        var loaded = store.Load();

        Assert.NotNull(loaded);
        Assert.Equal(2, loaded.Tabs.Count);
        Assert.Equal(session.Tabs[1], loaded.Tabs[1]);
        Assert.Equal(1, loaded.SelectedIndex);
    }

    [Fact]
    public void Missing_or_corrupt_file_loads_as_null()
    {
        using var tmp = new TempDir();
        var path = Path.Combine(tmp.Path, "session.json");
        var store = new SessionStore(path);

        Assert.Null(store.Load());

        File.WriteAllText(path, "{ not json");
        Assert.Null(store.Load());
    }

    [Fact]
    public void Empty_tab_list_loads_as_null()
    {
        using var tmp = new TempDir();
        var store = new SessionStore(Path.Combine(tmp.Path, "session.json"));
        store.Save(new SessionSnapshot([], 0));
        Assert.Null(store.Load());
    }

    [Fact]
    public void Selected_index_is_clamped_to_the_tab_count()
    {
        using var tmp = new TempDir();
        var store = new SessionStore(Path.Combine(tmp.Path, "session.json"));
        store.Save(new SessionSnapshot([new TabSnapshot("C:\\a", "C:\\b", PaneSide.Left)], 5));
        Assert.Equal(0, store.Load()!.SelectedIndex);
    }
}
