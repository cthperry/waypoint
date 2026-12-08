using System.Text.Json;
using System.Text.Json.Serialization;

namespace Waypoint.Core;

/// <summary>把分頁與窗格路徑存成 JSON，重開程式時還原。</summary>
public sealed class SessionStore
{
    private static readonly JsonSerializerOptions Options = new()
    {
        WriteIndented = true,
        Converters = { new JsonStringEnumConverter() },
    };

    public SessionStore(string filePath)
    {
        FilePath = filePath;
    }

    public string FilePath { get; }

    public static string DefaultPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Waypoint", "session.json");

    public void Save(SessionSnapshot snapshot)
    {
        var directory = Path.GetDirectoryName(FilePath);
        if (!string.IsNullOrEmpty(directory)) Directory.CreateDirectory(directory);
        var temp = FilePath + ".tmp";
        File.WriteAllText(temp, JsonSerializer.Serialize(snapshot, Options));
        File.Move(temp, FilePath, overwrite: true);
    }

    /// <summary>讀取上次的工作階段；沒有檔案、內容損壞或沒有分頁時回傳 null。</summary>
    public SessionSnapshot? Load()
    {
        if (!File.Exists(FilePath)) return null;
        try
        {
            var snapshot = JsonSerializer.Deserialize<SessionSnapshot>(File.ReadAllText(FilePath), Options);
            if (snapshot?.Tabs is not { Count: > 0 } tabs) return null;
            var index = Math.Clamp(snapshot.SelectedIndex, 0, tabs.Count - 1);
            return snapshot with { SelectedIndex = index };
        }
        catch (Exception ex) when (ex is JsonException or IOException or UnauthorizedAccessException or NotSupportedException)
        {
            return null;
        }
    }
}
