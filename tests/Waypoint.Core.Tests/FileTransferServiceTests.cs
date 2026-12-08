namespace Waypoint.Core.Tests;

public class FileTransferServiceTests
{
    private static string Read(string path) => File.ReadAllText(path);

    [Fact]
    public void Copies_files_and_folders_recursively()
    {
        using var tmp = new TempDir();
        var src = tmp.Dir("src");
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(src, "a.txt"), "A");
        var sub = Directory.CreateDirectory(Path.Combine(src, "photos")).FullName;
        File.WriteAllText(Path.Combine(sub, "p.jpg"), "P");

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [Path.Combine(src, "a.txt"), sub], dst));

        Assert.Equal(2, result.Succeeded);
        Assert.False(result.HasErrors);
        Assert.Equal("A", Read(Path.Combine(dst, "a.txt")));
        Assert.Equal("P", Read(Path.Combine(dst, "photos", "p.jpg")));
        Assert.True(File.Exists(Path.Combine(src, "a.txt")));
    }

    [Fact]
    public void Move_removes_the_source()
    {
        using var tmp = new TempDir();
        var src = tmp.Dir("src");
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(src, "a.txt"), "A");
        var folder = Directory.CreateDirectory(Path.Combine(src, "case")).FullName;
        File.WriteAllText(Path.Combine(folder, "r.txt"), "R");

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Move, [Path.Combine(src, "a.txt"), folder], dst));

        Assert.Equal(2, result.Succeeded);
        Assert.False(File.Exists(Path.Combine(src, "a.txt")));
        Assert.False(Directory.Exists(folder));
        Assert.Equal("R", Read(Path.Combine(dst, "case", "r.txt")));
    }

    [Theory]
    [InlineData(ConflictPolicy.KeepBoth, "new", "old", "a - 複本.txt")]
    [InlineData(ConflictPolicy.Overwrite, "new", null, null)]
    [InlineData(ConflictPolicy.Skip, "old", null, null)]
    public void Conflicts_follow_the_policy(ConflictPolicy policy, string expectedInA, string? expectedOld, string? copyName)
    {
        using var tmp = new TempDir();
        var src = tmp.Dir("src");
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(src, "a.txt"), "new");
        File.WriteAllText(Path.Combine(dst, "a.txt"), "old");
        var job = new TransferJob(TransferKind.Copy, [Path.Combine(src, "a.txt")], dst, policy);

        Assert.Equal(1, FileTransferService.CountConflicts(job));
        var result = new FileTransferService().Run(job);

        if (policy == ConflictPolicy.KeepBoth)
        {
            Assert.Equal(expectedOld, Read(Path.Combine(dst, "a.txt")));
            Assert.Equal(expectedInA, Read(Path.Combine(dst, copyName!)));
        }
        else
        {
            Assert.Equal(expectedInA, Read(Path.Combine(dst, "a.txt")));
        }
        Assert.Equal(policy == ConflictPolicy.Skip ? 1 : 0, result.Skipped);
    }

    [Fact]
    public void Copying_into_the_same_folder_makes_a_copy()
    {
        using var tmp = new TempDir();
        var file = tmp.File("報告.docx", 3);

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [file], tmp.Path));

        Assert.Equal(1, result.Succeeded);
        Assert.True(File.Exists(Path.Combine(tmp.Path, "報告 - 複本.docx")));
        Assert.Equal(0, FileTransferService.CountConflicts(new TransferJob(TransferKind.Copy, [file], tmp.Path)));
    }

    [Fact]
    public void A_folder_cannot_go_inside_itself()
    {
        using var tmp = new TempDir();
        var folder = tmp.Dir("a");
        var inner = Directory.CreateDirectory(Path.Combine(folder, "b")).FullName;

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [folder], inner));

        Assert.Single(result.Errors);
        Assert.False(Directory.Exists(Path.Combine(inner, "a")));
    }

    [Fact]
    public void Missing_source_is_reported_and_others_continue()
    {
        using var tmp = new TempDir();
        var dst = tmp.Dir("dst");
        var ok = tmp.File("ok.txt");

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [Path.Combine(tmp.Path, "gone.txt"), ok], dst));

        Assert.Equal(1, result.Succeeded);
        Assert.Single(result.Errors);
    }

    [Fact]
    public async Task Queue_runs_jobs_one_after_another()
    {
        using var tmp = new TempDir();
        var dst = tmp.Dir("dst");
        var files = Enumerable.Range(1, 3).Select(i => tmp.File($"f{i}.txt")).ToList();
        var queue = new TransferQueue(new FileTransferService());

        var results = await Task.WhenAll(files.Select(f => queue.RunAsync(new TransferJob(TransferKind.Copy, [f], dst))));

        Assert.All(results, r => Assert.Equal(1, r.Succeeded));
        Assert.Equal(0, queue.Pending);
        Assert.Equal(3, Directory.GetFiles(dst).Length);
    }

    [Fact]
    public void Failed_overwrite_keeps_the_existing_destination()
    {
        if (!OperatingSystem.IsWindows()) return; // 檔案鎖定只有 Windows 會強制執行
        using var tmp = new TempDir();
        var src = tmp.Dir("src");
        var dst = tmp.Dir("dst");
        var source = Path.Combine(src, "a.txt");
        File.WriteAllText(source, "new");
        File.WriteAllText(Path.Combine(dst, "a.txt"), "old");

        TransferResult result;
        using (File.Open(source, FileMode.Open, FileAccess.Read, FileShare.None))
        {
            result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [source], dst, ConflictPolicy.Overwrite));
        }

        Assert.Single(result.Errors);
        Assert.Equal("old", Read(Path.Combine(dst, "a.txt")));
        Assert.Equal(["a.txt"], Directory.GetFiles(dst).Select(Path.GetFileName));
    }

    [Fact]
    public void Overwrite_replaces_a_folder_and_leaves_no_temporary_items()
    {
        using var tmp = new TempDir();
        var src = Directory.CreateDirectory(Path.Combine(tmp.Path, "src", "case")).FullName;
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(src, "new.txt"), "N");
        var existing = Directory.CreateDirectory(Path.Combine(dst, "case")).FullName;
        File.WriteAllText(Path.Combine(existing, "old.txt"), "O");

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Move, [src], dst, ConflictPolicy.Overwrite));

        Assert.Equal(1, result.Succeeded);
        Assert.True(File.Exists(Path.Combine(dst, "case", "new.txt")));
        Assert.False(File.Exists(Path.Combine(dst, "case", "old.txt")));
        Assert.Equal(["case"], Directory.GetFileSystemEntries(dst).Select(Path.GetFileName));
        Assert.False(Directory.Exists(src));
    }

    [Fact]
    public void Failed_folder_copy_leaves_nothing_at_the_destination()
    {
        if (!OperatingSystem.IsWindows()) return; // 檔案鎖定只有 Windows 會強制執行
        using var tmp = new TempDir();
        var folder = Directory.CreateDirectory(Path.Combine(tmp.Path, "src", "case")).FullName;
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(folder, "a.txt"), "A");
        var locked = Path.Combine(folder, "b.txt");
        File.WriteAllText(locked, "B");

        TransferResult result;
        using (File.Open(locked, FileMode.Open, FileAccess.Read, FileShare.None))
        {
            result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [folder], dst));
        }

        Assert.Single(result.Errors);
        Assert.Empty(Directory.GetFileSystemEntries(dst));
    }

    [Fact]
    public void Copying_a_folder_with_a_link_back_to_itself_does_not_recurse()
    {
        using var tmp = new TempDir();
        var folder = Directory.CreateDirectory(Path.Combine(tmp.Path, "src", "case")).FullName;
        var dst = tmp.Dir("dst");
        File.WriteAllText(Path.Combine(folder, "a.txt"), "A");
        try
        {
            Directory.CreateSymbolicLink(Path.Combine(folder, "loop"), folder);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return; // 這台機器不允許建立連結，無法測試
        }

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [folder], dst));

        Assert.False(result.HasErrors);
        Assert.Equal("A", Read(Path.Combine(dst, "case", "a.txt")));
        var copiedLink = new DirectoryInfo(Path.Combine(dst, "case", "loop"));
        Assert.Equal(folder, copiedLink.LinkTarget);
    }

    [Fact]
    public void Copying_a_folder_into_an_alias_of_itself_is_rejected()
    {
        using var tmp = new TempDir();
        var folder = Directory.CreateDirectory(Path.Combine(tmp.Path, "src", "case")).FullName;
        File.WriteAllText(Path.Combine(folder, "a.txt"), "A");
        var alias = Path.Combine(tmp.Path, "alias");
        try
        {
            Directory.CreateSymbolicLink(alias, folder);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return; // 這台機器不允許建立連結，無法測試
        }

        var result = new FileTransferService().Run(new TransferJob(TransferKind.Copy, [folder], alias));

        Assert.Single(result.Errors);
        Assert.Equal(["a.txt"], Directory.GetFileSystemEntries(folder).Select(Path.GetFileName));
    }
}
