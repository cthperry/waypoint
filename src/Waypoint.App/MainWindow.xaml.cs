using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Waypoint.Core;

namespace Waypoint.App;

public sealed partial class MainWindow : Window
{
    private readonly SessionStore _store = new(SessionStore.DefaultPath);
    private readonly TransferQueue _queue = new(new FileTransferService());
    private RenameJournal? _lastRename;

    public MainWindow()
    {
        InitializeComponent();
        AppWindow.Resize(new Windows.Graphics.SizeInt32(1400, 820));
        RestoreSession();
        Closed += (_, _) => SaveSession();
    }

    private static string Home => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

    private static string DefaultRight
    {
        get
        {
            var downloads = Path.Combine(Home, "Downloads");
            return Directory.Exists(downloads) ? downloads : Home;
        }
    }

    private TabContext? CurrentTab => (Tabs.SelectedItem as TabViewItem)?.Tag as TabContext;

    private void RestoreSession()
    {
        var session = _store.Load();
        if (session is null)
        {
            AddTab(new DualPaneTab(Home, DefaultRight));
            return;
        }

        foreach (var snapshot in session.Tabs)
        {
            AddTab(DualPaneTab.FromSnapshot(snapshot, Home), select: false);
        }
        Tabs.SelectedIndex = session.SelectedIndex;
    }

    private void SaveSession()
    {
        var tabs = Tabs.TabItems.OfType<TabViewItem>()
            .Select(item => ((TabContext)item.Tag).Model.ToSnapshot())
            .ToList();
        try
        {
            _store.Save(new SessionSnapshot(tabs, Math.Max(0, Tabs.SelectedIndex)));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // 儲存失敗不影響關閉程式；下次啟動改用預設分頁。
        }
    }

    private void AddTab(DualPaneTab model, bool select = true)
    {
        var left = new FilePane();
        var right = new FilePane();
        Grid.SetColumn(right, 1);

        var layout = new Grid { ColumnSpacing = 8, Padding = new Thickness(8) };
        layout.ColumnDefinitions.Add(new ColumnDefinition());
        layout.ColumnDefinitions.Add(new ColumnDefinition());
        layout.Children.Add(left);
        layout.Children.Add(right);

        var item = new TabViewItem
        {
            Content = layout,
            IconSource = new FontIconSource { Glyph = "" },
        };
        var context = new TabContext(model, left, right, item);
        item.Tag = context;

        left.Activated += (_, _) => SetActive(context, PaneSide.Left);
        right.Activated += (_, _) => SetActive(context, PaneSide.Right);
        left.PathChanged += (_, _) => UpdateHeader(context);
        right.PathChanged += (_, _) => UpdateHeader(context);
        left.SwitchPaneRequested += (_, _) => right.FocusList();
        right.SwitchPaneRequested += (_, _) => left.FocusList();
        left.CommandRequested += (_, command) => OnPaneCommand(left, right, command);
        right.CommandRequested += (_, command) => OnPaneCommand(right, left, command);

        left.Attach(model.Left);
        right.Attach(model.Right);
        SetActive(context, model.ActiveSide);

        Tabs.TabItems.Add(item);
        if (select) Tabs.SelectedItem = item;
    }

    private static void SetActive(TabContext context, PaneSide side)
    {
        context.Model.ActiveSide = side;
        context.Left.IsActive = side == PaneSide.Left;
        context.Right.IsActive = side == PaneSide.Right;
        UpdateHeader(context);
    }

    private static void UpdateHeader(TabContext context)
    {
        context.Item.Header = context.Model.Title;
        ToolTipService.SetToolTip(context.Item, context.Model.Active.CurrentPath);
    }

    private void NewTabFromCurrent()
    {
        var current = CurrentTab;
        AddTab(current is null
            ? new DualPaneTab(Home, DefaultRight)
            : new DualPaneTab(current.Model.Active.CurrentPath, current.Model.Inactive.CurrentPath));
    }

    private void CloseTab(TabViewItem item)
    {
        if (Tabs.TabItems.Count <= 1) return;
        Tabs.TabItems.Remove(item);
    }

    private void OnAddTabClick(TabView sender, object args) => NewTabFromCurrent();

    private void OnTabCloseRequested(TabView sender, TabViewTabCloseRequestedEventArgs args) => CloseTab(args.Tab);

    private void OnTabSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        var current = CurrentTab;
        if (current is null) return;
        DispatcherQueue.TryEnqueue(() => current.ActivePane.FocusList());
    }

    private void OnNewTabAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        NewTabFromCurrent();
    }

    private void OnCloseTabAccelerator(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = true;
        if (Tabs.SelectedItem is TabViewItem item) CloseTab(item);
    }

    private async void OnPaneCommand(FilePane source, FilePane target, PaneCommand command)
    {
        try
        {
            switch (command)
            {
                case PaneCommand.Copy:
                    await TransferAsync(source, target, TransferKind.Copy);
                    break;
                case PaneCommand.Move:
                    await TransferAsync(source, target, TransferKind.Move);
                    break;
                case PaneCommand.Rename:
                    await RenameAsync(source, target);
                    break;
                case PaneCommand.Delete:
                    await DeleteAsync(source, target);
                    break;
                case PaneCommand.UndoRename:
                    await UndoRenameAsync();
                    break;
            }
        }
        catch (Exception ex)
        {
            JobStatusText.Text = $"作業失敗：{ex.Message}";
        }
    }

    private async Task TransferAsync(FilePane source, FilePane target, TransferKind kind)
    {
        var verb = kind == TransferKind.Copy ? "複製" : "移動";
        var paths = source.SelectedPaths;
        if (paths.Count == 0)
        {
            source.ShowStatus($"請先選取要{verb}的項目");
            return;
        }
        if (kind == TransferKind.Move && PathUtils.AreSame(source.CurrentPath, target.CurrentPath))
        {
            source.ShowStatus("兩側是同一個資料夾");
            return;
        }

        var destination = target.CurrentPath;
        var job = new TransferJob(kind, paths, destination);
        var conflicts = FileTransferService.CountConflicts(job);
        if (conflicts > 0)
        {
            var policy = await AskConflictPolicyAsync(conflicts, DualPaneTab.DisplayName(destination));
            if (policy is null) return;
            job = job with { Policy = policy.Value };
        }

        var label = $"{verb} {paths.Count} 個項目到「{DualPaneTab.DisplayName(destination)}」";
        JobStatusText.Text = _queue.Pending > 0 ? $"排隊中：{label}" : $"{label}…";
        var progress = new Progress<TransferProgress>(p =>
        {
            if (p.CurrentItem is not null) JobStatusText.Text = $"{label}（{p.ItemsDone + 1}/{p.ItemsTotal}）：{p.CurrentItem}";
        });

        var result = await _queue.RunAsync(job, progress);

        var summary = $"已{label}：成功 {result.Succeeded}";
        if (result.Skipped > 0) summary += $"，略過 {result.Skipped}";
        if (result.HasErrors) summary += $"，失敗 {result.Errors.Count}（{result.Errors[0]}）";
        JobStatusText.Text = summary;

        await source.RefreshAsync();
        if (!PathUtils.AreSame(source.CurrentPath, target.CurrentPath)) await target.RefreshAsync();
    }

    private async Task<ConflictPolicy?> AskConflictPolicyAsync(int conflicts, string destinationName)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            Title = "目的地有同名項目",
            Content = $"「{destinationName}」已經有 {conflicts} 個同名的項目，要怎麼處理？",
            PrimaryButtonText = "保留兩者",
            SecondaryButtonText = "覆蓋",
            CloseButtonText = "略過同名項目",
            DefaultButton = ContentDialogButton.Primary,
        };
        return (await dialog.ShowAsync()) switch
        {
            ContentDialogResult.Primary => ConflictPolicy.KeepBoth,
            ContentDialogResult.Secondary => ConflictPolicy.Overwrite,
            _ => ConflictPolicy.Skip,
        };
    }

    private async Task RenameAsync(FilePane source, FilePane other)
    {
        var selected = source.SelectedPaths;
        var paths = selected.Count > 0 ? selected : source.VisiblePaths;
        if (paths.Count == 0)
        {
            source.ShowStatus("這個資料夾沒有可以改名的項目");
            return;
        }

        var panel = new BatchRenamePanel();
        panel.Load(paths, selected.Count > 0
            ? $"套用到已選取的 {paths.Count} 個項目"
            : $"未選取項目，將套用到目前清單中的全部 {paths.Count} 個項目");

        var dialog = new ContentDialog
        {
            XamlRoot = Content.XamlRoot,
            Title = "批次改名",
            Content = panel,
            PrimaryButtonText = "套用",
            CloseButtonText = "取消",
            DefaultButton = ContentDialogButton.Primary,
            IsPrimaryButtonEnabled = false,
        };
        panel.PlanChanged += (_, _) => dialog.IsPrimaryButtonEnabled = panel.Plan.CanApply;

        if (await dialog.ShowAsync() != ContentDialogResult.Primary || !panel.Plan.CanApply) return;

        var plan = panel.Plan;
        try
        {
            _lastRename = await Task.Run(() => BatchRenamer.Apply(plan));
            UndoRenameButton.Visibility = Visibility.Visible;
            JobStatusText.Text = $"已改名 {_lastRename.Applied.Count} 個項目";
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            JobStatusText.Text = $"改名失敗，已全部還原：{ex.Message}";
        }

        await source.RefreshAsync();
        if (!PathUtils.AreSame(source.CurrentPath, other.CurrentPath)) await other.RefreshAsync();
    }

    private async Task UndoRenameAsync()
    {
        var journal = _lastRename;
        if (journal is null)
        {
            JobStatusText.Text = "沒有可以復原的改名";
            return;
        }

        try
        {
            await Task.Run(() => BatchRenamer.Undo(journal));
            _lastRename = null;
            UndoRenameButton.Visibility = Visibility.Collapsed;
            JobStatusText.Text = $"已復原 {journal.Applied.Count} 個項目的名稱";
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            JobStatusText.Text = $"復原失敗：{ex.Message}";
        }

        // 改名可能是在別的分頁做的，所以重新整理所有正在顯示這些資料夾的窗格。
        var folders = journal.Applied.Select(i => i.Directory).Distinct().ToList();
        var panes = Tabs.TabItems.OfType<TabViewItem>()
            .Select(i => i.Tag).OfType<TabContext>()
            .SelectMany(t => new[] { t.Left, t.Right });
        foreach (var pane in panes)
        {
            if (folders.Any(f => PathUtils.AreSame(f, pane.CurrentPath))) await pane.RefreshAsync();
        }
    }

    private async Task DeleteAsync(FilePane source, FilePane other)
    {
        var paths = source.SelectedPaths;
        if (paths.Count == 0)
        {
            source.ShowStatus("請先選取要刪除的項目");
            return;
        }

        JobStatusText.Text = $"正在把 {paths.Count} 個項目移到資源回收筒…";
        var errors = await Task.Run(() => RecycleBin.Send(paths));
        JobStatusText.Text = errors.Count == 0
            ? $"已把 {paths.Count} 個項目移到資源回收筒"
            : $"有 {errors.Count} 個項目無法刪除（{errors[0]}）";

        await source.RefreshAsync();
        if (!PathUtils.AreSame(source.CurrentPath, other.CurrentPath)) await other.RefreshAsync();
    }

    private async void OnUndoRenameClick(object sender, RoutedEventArgs e) => await UndoRenameAsync();

    private sealed record TabContext(DualPaneTab Model, FilePane Left, FilePane Right, TabViewItem Item)
    {
        public FilePane ActivePane => Model.ActiveSide == PaneSide.Left ? Left : Right;
    }
}
