namespace Waypoint.Core;

/// <summary>列出資料夾內容；在背景執行緒執行，畫面不會因慢速磁碟而卡住。</summary>
public sealed class DirectoryListingService
{
    public Task<IReadOnlyList<FileEntry>> ListAsync(string path, bool showHidden = false, CancellationToken cancellationToken = default)
        => Task.Run(() => List(path, showHidden, cancellationToken), cancellationToken);

    public IReadOnlyList<FileEntry> List(string path, bool showHidden = false, CancellationToken cancellationToken = default)
    {
        var options = new EnumerationOptions
        {
            IgnoreInaccessible = true,
            RecurseSubdirectories = false,
            ReturnSpecialDirectories = false,
            AttributesToSkip = showHidden ? (FileAttributes)0 : FileAttributes.Hidden | FileAttributes.System,
        };

        var result = new List<FileEntry>();
        foreach (var info in new DirectoryInfo(path).EnumerateFileSystemInfos("*", options))
        {
            cancellationToken.ThrowIfCancellationRequested();
            bool isDirectory = info is DirectoryInfo;
            long? size = info is FileInfo file ? file.Length : null;
            result.Add(new FileEntry(info.Name, info.FullName, isDirectory, size, info.LastWriteTime));
        }

        result.Sort(EntryComparer.Instance);
        return result;
    }
}
