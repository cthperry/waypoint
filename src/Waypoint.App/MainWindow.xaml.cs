using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Waypoint.Core;

namespace Waypoint.App;

public sealed partial class MainWindow : Window
{
    private readonly SessionStore _store = new(SessionStore.DefaultPath);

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

    private sealed record TabContext(DualPaneTab Model, FilePane Left, FilePane Right, TabViewItem Item)
    {
        public FilePane ActivePane => Model.ActiveSide == PaneSide.Left ? Left : Right;
    }
}
