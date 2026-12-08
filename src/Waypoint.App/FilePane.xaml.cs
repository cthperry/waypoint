using System.Diagnostics;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Waypoint.Core;
using Windows.System;
using Windows.UI.Core;

namespace Waypoint.App;

/// <summary>一個檔案窗格：路徑列、篩選、清單與狀態列。瀏覽狀態由外部的 PaneNavigator 持有。</summary>
public sealed partial class FilePane : UserControl
{
    private readonly DirectoryListingService _listing = new();
    private PaneNavigator? _nav;
    private IReadOnlyList<FileEntry> _entries = Array.Empty<FileEntry>();
    private CancellationTokenSource? _loadCts;
    private bool _isActive;

    public FilePane()
    {
        InitializeComponent();
    }

    /// <summary>窗格取得焦點（點選或鍵盤移入）時觸發。</summary>
    public event EventHandler? Activated;

    /// <summary>窗格切換到其他資料夾時觸發。</summary>
    public event EventHandler? PathChanged;

    /// <summary>在清單按 Tab，要求把焦點移到另一側窗格。</summary>
    public event EventHandler? SwitchPaneRequested;

    public PaneNavigator Navigator => _nav ?? throw new InvalidOperationException("窗格尚未連結瀏覽狀態。");

    public bool IsActive
    {
        get => _isActive;
        set
        {
            _isActive = value;
            var key = value ? "AccentFillColorDefaultBrush" : "CardStrokeColorDefaultBrush";
            if (Application.Current.Resources.TryGetValue(key, out var brush) && brush is Brush b)
            {
                Root.BorderBrush = b;
            }
        }
    }

    public void Attach(PaneNavigator navigator)
    {
        _nav = navigator;
        _ = LoadAsync();
    }

    public void FocusList() => FileList.Focus(FocusState.Keyboard);

    public Task RefreshAsync() => LoadAsync();

    private async Task LoadAsync()
    {
        if (_nav is null) return;
        _loadCts?.Cancel();
        var cts = new CancellationTokenSource();
        _loadCts = cts;

        var path = _nav.CurrentPath;
        PathBox.Text = path;
        BackButton.IsEnabled = _nav.CanGoBack;
        ForwardButton.IsEnabled = _nav.CanGoForward;
        UpButton.IsEnabled = _nav.CanGoUp;
        StatusText.Text = "讀取中…";

        try
        {
            var entries = await _listing.ListAsync(path, showHidden: false, cts.Token);
            if (cts.IsCancellationRequested) return;
            _entries = entries;
            ApplyFilter();
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException)
        {
            _entries = Array.Empty<FileEntry>();
            FileList.ItemsSource = null;
            StatusText.Text = $"無法讀取這個資料夾：{ex.Message}";
        }
    }

    private void ApplyFilter()
    {
        var shown = EntryFilter.Apply(_entries, FilterBox.Text).Select(e => new FileItem(e)).ToList();
        FileList.ItemsSource = shown;
        StatusText.Text = string.IsNullOrWhiteSpace(FilterBox.Text)
            ? $"{shown.Count} 個項目"
            : $"{shown.Count} / {_entries.Count} 個項目符合篩選";
    }

    private void Navigate(string path)
    {
        if (Navigator.NavigateTo(path)) AfterNavigation();
    }

    private void AfterNavigation()
    {
        FilterBox.Text = string.Empty;
        PathChanged?.Invoke(this, EventArgs.Empty);
        _ = LoadAsync();
    }

    private void Open(FileItem item)
    {
        if (item.Entry.IsDirectory)
        {
            Navigate(item.Entry.FullPath);
            return;
        }

        try
        {
            Process.Start(new ProcessStartInfo(item.Entry.FullPath) { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            StatusText.Text = $"無法開啟「{item.Name}」：{ex.Message}";
        }
    }

    private void GoBack()
    {
        if (Navigator.GoBack()) AfterNavigation();
    }

    private void GoForward()
    {
        if (Navigator.GoForward()) AfterNavigation();
    }

    private void GoUp()
    {
        if (Navigator.GoUp()) AfterNavigation();
    }

    private void OnBack(object sender, RoutedEventArgs e) => GoBack();

    private void OnForward(object sender, RoutedEventArgs e) => GoForward();

    private void OnUp(object sender, RoutedEventArgs e) => GoUp();

    private void OnFilterChanged(object sender, TextChangedEventArgs e) => ApplyFilter();

    private void OnRootGotFocus(object sender, RoutedEventArgs e) => Activated?.Invoke(this, EventArgs.Empty);

    private void OnRootKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.KeyStatus.IsMenuKeyDown)
        {
            switch (e.Key)
            {
                case VirtualKey.Left: GoBack(); e.Handled = true; break;
                case VirtualKey.Right: GoForward(); e.Handled = true; break;
                case VirtualKey.Up: GoUp(); e.Handled = true; break;
            }
            return;
        }

        bool ctrl = InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control).HasFlag(CoreVirtualKeyStates.Down);
        if (ctrl && e.Key == VirtualKey.R)
        {
            e.Handled = true;
            _ = LoadAsync();
        }
    }

    private void OnPathKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key != VirtualKey.Enter) return;
        e.Handled = true;
        var text = Environment.ExpandEnvironmentVariables(PathBox.Text.Trim().Trim('"'));
        if (Directory.Exists(text))
        {
            Navigate(text);
            FocusList();
        }
        else
        {
            StatusText.Text = $"找不到資料夾：{text}";
        }
    }

    private void OnListDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        var item = (e.OriginalSource as FrameworkElement)?.DataContext as FileItem ?? FileList.SelectedItem as FileItem;
        if (item is not null) Open(item);
    }

    private void OnListKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.Enter when FileList.SelectedItem is FileItem item:
                e.Handled = true;
                Open(item);
                break;
            case VirtualKey.Back:
                e.Handled = true;
                GoUp();
                break;
            case VirtualKey.Tab:
                e.Handled = true;
                SwitchPaneRequested?.Invoke(this, EventArgs.Empty);
                break;
        }
    }
}
