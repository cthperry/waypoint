using System.Diagnostics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Waypoint.Core;
using Windows.System;

namespace Waypoint.App;

public sealed partial class MainWindow : Window
{
    private readonly DirectoryListingService _listing = new();
    private readonly PaneNavigator _nav;
    private IReadOnlyList<FileEntry> _entries = Array.Empty<FileEntry>();
    private CancellationTokenSource? _loadCts;

    public MainWindow()
    {
        InitializeComponent();
        AppWindow.Resize(new Windows.Graphics.SizeInt32(1200, 760));
        _nav = new PaneNavigator(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile));
        _ = LoadAsync();
    }

    private async Task LoadAsync()
    {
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
        if (_nav.NavigateTo(path)) AfterNavigation();
    }

    private void AfterNavigation()
    {
        FilterBox.Text = string.Empty;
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

    private void OnBack(object sender, RoutedEventArgs e)
    {
        if (_nav.GoBack()) AfterNavigation();
    }

    private void OnForward(object sender, RoutedEventArgs e)
    {
        if (_nav.GoForward()) AfterNavigation();
    }

    private void OnUp(object sender, RoutedEventArgs e)
    {
        if (_nav.GoUp()) AfterNavigation();
    }

    private void OnRefresh(object sender, RoutedEventArgs e) => _ = LoadAsync();

    private void OnFilterChanged(object sender, TextChangedEventArgs e) => ApplyFilter();

    private void OnPathKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key != VirtualKey.Enter) return;
        e.Handled = true;
        var text = Environment.ExpandEnvironmentVariables(PathBox.Text.Trim().Trim('"'));
        if (Directory.Exists(text))
        {
            Navigate(text);
            FileList.Focus(FocusState.Keyboard);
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
        if (e.Key == VirtualKey.Enter && FileList.SelectedItem is FileItem item)
        {
            e.Handled = true;
            Open(item);
        }
        else if (e.Key == VirtualKey.Back)
        {
            e.Handled = true;
            if (_nav.GoUp()) AfterNavigation();
        }
    }
}
