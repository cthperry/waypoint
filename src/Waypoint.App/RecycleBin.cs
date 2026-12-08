using Microsoft.VisualBasic.FileIO;

namespace Waypoint.App;

/// <summary>透過 Windows 殼層把檔案或資料夾移到資源回收筒（可從回收筒還原）。</summary>
internal static class RecycleBin
{
    public static IReadOnlyList<string> Send(IEnumerable<string> paths)
    {
        var errors = new List<string>();
        foreach (var path in paths)
        {
            try
            {
                if (Directory.Exists(path))
                    FileSystem.DeleteDirectory(path, UIOption.OnlyErrorDialogs, RecycleOption.SendToRecycleBin);
                else
                    FileSystem.DeleteFile(path, UIOption.OnlyErrorDialogs, RecycleOption.SendToRecycleBin);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or OperationCanceledException)
            {
                errors.Add($"{Path.GetFileName(path)}：{ex.Message}");
            }
        }
        return errors;
    }
}
