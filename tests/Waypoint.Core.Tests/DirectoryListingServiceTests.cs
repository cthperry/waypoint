namespace Waypoint.Core.Tests;

public class DirectoryListingServiceTests
{
    [Fact]
    public async Task Lists_folders_first_then_files_in_natural_order()
    {
        using var tmp = new TempDir();
        tmp.File("b10.txt", 10);
        tmp.File("b2.txt", 20);
        tmp.Dir("zeta");
        tmp.Dir("alpha");

        var entries = await new DirectoryListingService().ListAsync(tmp.Path);

        Assert.Equal(["alpha", "zeta", "b2.txt", "b10.txt"], entries.Select(e => e.Name));
        Assert.True(entries[0].IsDirectory);
        Assert.Null(entries[0].Size);
        Assert.Equal(20, entries[2].Size);
    }

    [Fact]
    public void Hidden_files_are_skipped_unless_requested()
    {
        using var tmp = new TempDir();
        tmp.File("visible.txt");
        var hidden = tmp.File(".hidden.txt");
        File.SetAttributes(hidden, FileAttributes.Hidden);

        var service = new DirectoryListingService();

        Assert.Equal(["visible.txt"], service.List(tmp.Path).Select(e => e.Name));
        Assert.Equal(2, service.List(tmp.Path, showHidden: true).Count);
    }

    [Fact]
    public void Missing_folder_throws_DirectoryNotFound()
    {
        using var tmp = new TempDir();
        Assert.Throws<DirectoryNotFoundException>(() => new DirectoryListingService().List(Path.Combine(tmp.Path, "nope")));
    }
}
