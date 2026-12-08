using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Waypoint.Core;
using Windows.UI.Text;

namespace Waypoint.App;

public sealed class RenamePreviewRow
{
    public RenamePreviewRow(RenamePlanItem item)
    {
        OldName = item.OldName;
        NewName = item.NewName;
        Problem = item.Problem ?? string.Empty;
        HasProblem = item.Problem is not null;
        Weight = item.Changed ? FontWeights.SemiBold : FontWeights.Normal;
    }

    public string OldName { get; }
    public string NewName { get; }
    public string Problem { get; }
    public bool HasProblem { get; }
    public FontWeight Weight { get; }
}

/// <summary>批次改名的規則欄位與即時預覽。</summary>
public sealed partial class BatchRenamePanel : UserControl
{
    private IReadOnlyList<string> _paths = [];
    private bool _ready;

    public BatchRenamePanel()
    {
        InitializeComponent();
        _ready = true;
    }

    public event EventHandler? PlanChanged;

    public RenamePlan Plan { get; private set; } = new([]);

    public void Load(IReadOnlyList<string> paths, string scopeDescription)
    {
        _paths = paths;
        ScopeText.Text = scopeDescription;
        Recompute();
    }

    private RenameRules Rules => new()
    {
        Find = FindBox.Text,
        Replace = ReplaceBox.Text,
        UseRegex = RegexBox.IsChecked == true,
        Prefix = PrefixBox.Text,
        Suffix = SuffixBox.Text,
        AddNumber = NumberBox.IsChecked == true,
        StartNumber = double.IsNaN(StartBox.Value) ? 1 : (int)StartBox.Value,
        Case = CaseBox.SelectedIndex switch { 1 => CaseMode.Lower, 2 => CaseMode.Upper, _ => CaseMode.Keep },
    };

    private void Recompute()
    {
        if (!_ready) return;
        Plan = BatchRenamePlanner.Plan(_paths, Rules);
        PreviewList.ItemsSource = Plan.Items.Select(i => new RenamePreviewRow(i)).ToList();
        var problems = Plan.Items.Count(i => i.Problem is not null);
        SummaryText.Text = problems > 0
            ? $"有 {problems} 個名稱需要調整，修正後才能套用"
            : Plan.ChangedCount == 0 ? "設定規則後，上方會即時顯示新名稱" : $"將改名 {Plan.ChangedCount} 個項目";
        PlanChanged?.Invoke(this, EventArgs.Empty);
    }

    private void OnRuleChanged(object sender, TextChangedEventArgs e) => Recompute();

    private void OnRuleClicked(object sender, RoutedEventArgs e) => Recompute();

    private void OnStartChanged(NumberBox sender, NumberBoxValueChangedEventArgs args) => Recompute();

    private void OnCaseChanged(object sender, SelectionChangedEventArgs e)
    {
        Recompute();
    }
}
