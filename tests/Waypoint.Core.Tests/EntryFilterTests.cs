namespace Waypoint.Core.Tests;

public class EntryFilterTests
{
    private static readonly FileEntry[] Entries =
    [
        new("報告", "/x/報告", true, null, DateTime.MinValue),
        new("月報_2026-11.docx", "/x/月報_2026-11.docx", false, 1, DateTime.MinValue),
        new("IMG_0412.JPG", "/x/IMG_0412.JPG", false, 1, DateTime.MinValue),
        new("notes.txt", "/x/notes.txt", false, 1, DateTime.MinValue),
    ];

    [Fact]
    public void Blank_text_returns_everything()
    {
        Assert.Equal(4, EntryFilter.Apply(Entries, "  ").Count());
    }

    [Fact]
    public void Plain_text_matches_anywhere_ignoring_case()
    {
        Assert.Equal(["IMG_0412.JPG"], EntryFilter.Apply(Entries, "img").Select(e => e.Name));
        Assert.Equal(["報告", "月報_2026-11.docx"], EntryFilter.Apply(Entries, "報").Select(e => e.Name));
    }

    [Fact]
    public void Wildcards_match_the_whole_name()
    {
        Assert.Equal(["IMG_0412.JPG"], EntryFilter.Apply(Entries, "*.jpg").Select(e => e.Name));
        Assert.Empty(EntryFilter.Apply(Entries, "*.jp"));
        Assert.Equal(["notes.txt"], EntryFilter.Apply(Entries, "note?.txt").Select(e => e.Name));
    }
}
