namespace Waypoint.Core;

/// <summary>單一窗格的瀏覽狀態：目前路徑、上一頁／下一頁紀錄、上一層。</summary>
public sealed class PaneNavigator
{
    private readonly Stack<string> _back = new();
    private readonly Stack<string> _forward = new();

    public PaneNavigator(string startPath)
    {
        CurrentPath = Path.GetFullPath(startPath);
    }

    public string CurrentPath { get; private set; }
    public bool CanGoBack => _back.Count > 0;
    public bool CanGoForward => _forward.Count > 0;
    public bool CanGoUp => PathUtils.GetParent(CurrentPath) is not null;

    /// <summary>前往指定路徑；與目前路徑相同時不動作並回傳 false。</summary>
    public bool NavigateTo(string path)
    {
        var full = Path.GetFullPath(path);
        if (PathUtils.AreSame(full, CurrentPath)) return false;
        _back.Push(CurrentPath);
        _forward.Clear();
        CurrentPath = full;
        return true;
    }

    public bool GoUp()
    {
        var parent = PathUtils.GetParent(CurrentPath);
        return parent is not null && NavigateTo(parent);
    }

    public bool GoBack()
    {
        if (_back.Count == 0) return false;
        _forward.Push(CurrentPath);
        CurrentPath = _back.Pop();
        return true;
    }

    public bool GoForward()
    {
        if (_forward.Count == 0) return false;
        _back.Push(CurrentPath);
        CurrentPath = _forward.Pop();
        return true;
    }
}
