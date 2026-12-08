namespace Waypoint.Core.Tests;

public class NaturalStringComparerTests
{
    [Fact]
    public void Numbers_are_ordered_by_value()
    {
        var names = new List<string> { "file10.txt", "file2.txt", "File1.txt" };
        names.Sort(NaturalStringComparer.Instance);
        Assert.Equal(["File1.txt", "file2.txt", "file10.txt"], names);
    }

    [Fact]
    public void Leading_zeros_compare_equal_in_value()
    {
        Assert.True(NaturalStringComparer.Instance.Compare("IMG_009", "IMG_10") < 0);
    }

    [Fact]
    public void Shorter_prefix_comes_first()
    {
        Assert.True(NaturalStringComparer.Instance.Compare("report", "report-final") < 0);
    }
}
