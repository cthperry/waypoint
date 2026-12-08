namespace Waypoint.Core.Tests;

public class BatchRenameTests
{
    [Fact]
    public void Find_replace_prefix_and_numbers_keep_the_extension()
    {
        using var tmp = new TempDir();
        var a = tmp.File("IMG_0412.jpg");
        var b = tmp.File("IMG_0413.jpg");

        var plan = BatchRenamePlanner.Plan([a, b], new RenameRules
        {
            Find = "IMG_",
            Replace = "",
            Prefix = "冷氣異常",
            AddNumber = true,
        });

        Assert.Equal(["冷氣異常0412_001.jpg", "冷氣異常0413_002.jpg"], plan.Items.Select(i => i.NewName));
        Assert.True(plan.CanApply);
        Assert.Equal(2, plan.ChangedCount);
    }

    [Fact]
    public void Regex_rules_are_supported_and_bad_patterns_are_flagged()
    {
        using var tmp = new TempDir();
        var a = tmp.File("月報_2026-11.docx");

        var good = BatchRenamePlanner.Plan([a], new RenameRules { Find = @"(\d{4})-(\d{2})", Replace = "$1年$2月", UseRegex = true });
        Assert.Equal("月報_2026年11月.docx", good.Items[0].NewName);

        var bad = BatchRenamePlanner.Plan([a], new RenameRules { Find = "(", UseRegex = true });
        Assert.True(bad.HasProblems);
        Assert.False(bad.CanApply);
    }

    [Fact]
    public void Duplicate_new_names_and_existing_files_are_flagged()
    {
        using var tmp = new TempDir();
        var a = tmp.File("a1.txt");
        var b = tmp.File("a2.txt");
        tmp.File("keep.txt");

        var dup = BatchRenamePlanner.Plan([a, b], new RenameRules { Find = "a1", Replace = "a2" });
        Assert.Equal("與其他新名稱重複", dup.Items[0].Problem);

        var clash = BatchRenamePlanner.Plan([a], new RenameRules { Find = "a1", Replace = "keep" });
        Assert.Equal("與現有項目同名", clash.Items[0].Problem);

        var empty = BatchRenamePlanner.Plan([a], new RenameRules { Find = "a1", Replace = "" });
        Assert.Null(empty.Items[0].Problem);
        Assert.Equal(".txt", empty.Items[0].NewName);
    }

    [Fact]
    public void Invalid_characters_are_flagged()
    {
        using var tmp = new TempDir();
        var a = tmp.File("a.txt");
        var plan = BatchRenamePlanner.Plan([a], new RenameRules { Prefix = "x/" });
        Assert.Equal("含有不允許的字元", plan.Items[0].Problem);
    }

    [Fact]
    public void Apply_swaps_names_and_undo_restores_them()
    {
        using var tmp = new TempDir();
        File.WriteAllText(Path.Combine(tmp.Path, "a.txt"), "A");
        File.WriteAllText(Path.Combine(tmp.Path, "b.txt"), "B");

        var plan = new RenamePlan(
        [
            new RenamePlanItem(tmp.Path, "a.txt", "b.txt", null),
            new RenamePlanItem(tmp.Path, "b.txt", "a.txt", null),
        ]);
        var journal = BatchRenamer.Apply(plan);

        Assert.Equal("B", File.ReadAllText(Path.Combine(tmp.Path, "a.txt")));
        Assert.Equal("A", File.ReadAllText(Path.Combine(tmp.Path, "b.txt")));

        BatchRenamer.Undo(journal);
        Assert.Equal("A", File.ReadAllText(Path.Combine(tmp.Path, "a.txt")));
        Assert.Equal("B", File.ReadAllText(Path.Combine(tmp.Path, "b.txt")));
    }

    [Fact]
    public void Planned_rename_round_trips_through_apply_and_undo()
    {
        using var tmp = new TempDir();
        var a = tmp.File("報價單.pdf");
        var folder = tmp.Dir("案件");

        var plan = BatchRenamePlanner.Plan([a, folder], new RenameRules { Prefix = "2026-12_" });
        Assert.Equal(["2026-12_報價單.pdf", "2026-12_案件"], plan.Items.Select(i => i.NewName));

        var journal = BatchRenamer.Apply(plan);
        Assert.True(File.Exists(Path.Combine(tmp.Path, "2026-12_報價單.pdf")));
        Assert.True(Directory.Exists(Path.Combine(tmp.Path, "2026-12_案件")));

        BatchRenamer.Undo(journal);
        Assert.True(File.Exists(a));
        Assert.True(Directory.Exists(folder));
    }

    [Fact]
    public void A_plan_with_problems_cannot_be_applied()
    {
        var plan = new RenamePlan([new RenamePlanItem("/x", "a", "b", "與現有項目同名")]);
        Assert.Throws<InvalidOperationException>(() => BatchRenamer.Apply(plan));
    }

    [Fact]
    public void A_regex_that_times_out_is_reported_instead_of_throwing()
    {
        using var tmp = new TempDir();
        var a = tmp.File(new string('a', 40) + "!.txt");

        var plan = BatchRenamePlanner.Plan([a], new RenameRules { Find = "(a+)+$", Replace = "x", UseRegex = true });

        Assert.Equal("規則運算式執行逾時，請簡化規則", plan.Items[0].Problem);
        Assert.False(plan.CanApply);
    }

    [Theory]
    [InlineData("con")]
    [InlineData("NUL")]
    [InlineData("com1")]
    public void Reserved_device_names_are_rejected_in_the_preview(string replacement)
    {
        using var tmp = new TempDir();
        var a = tmp.File("a.txt");
        var plan = BatchRenamePlanner.Plan([a], new RenameRules { Find = "a", Replace = replacement });
        Assert.Equal("是 Windows 保留的裝置名稱", plan.Items[0].Problem);
        Assert.False(plan.CanApply);
    }

    [Fact]
    public void Names_that_only_start_with_a_device_name_are_allowed()
    {
        using var tmp = new TempDir();
        var a = tmp.File("a.txt");
        var plan = BatchRenamePlanner.Plan([a], new RenameRules { Find = "a", Replace = "console" });
        Assert.Null(plan.Items[0].Problem);
    }
}
