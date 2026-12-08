namespace Waypoint.Core;

public enum TransferKind
{
    Copy,
    Move,
}

/// <summary>目的地已有同名項目時的處理方式。</summary>
public enum ConflictPolicy
{
    KeepBoth,
    Overwrite,
    Skip,
}

public sealed record TransferJob(TransferKind Kind, IReadOnlyList<string> Sources, string DestinationDirectory, ConflictPolicy Policy = ConflictPolicy.KeepBoth);

public sealed record TransferProgress(int ItemsDone, int ItemsTotal, string? CurrentItem);

public sealed record TransferResult(int Succeeded, int Skipped, IReadOnlyList<string> Errors)
{
    public bool HasErrors => Errors.Count > 0;
}

/// <summary>複製與移動檔案或資料夾；在背景執行，可取消，逐項回報進度。</summary>
public sealed class FileTransferService
{
    /// <summary>目的地已有幾個同名項目（同資料夾內複製不算衝突，會自動改名）。</summary>
    public static int CountConflicts(TransferJob job) =>
        job.Sources.Count(source =>
        {
            var target = Path.Combine(job.DestinationDirectory, Path.GetFileName(Path.TrimEndingDirectorySeparator(source)));
            return PathUtils.Exists(target) && !PathUtils.AreSame(source, target);
        });

    public Task<TransferResult> RunAsync(TransferJob job, IProgress<TransferProgress>? progress = null, CancellationToken cancellationToken = default)
        => Task.Run(() => Run(job, progress, cancellationToken), cancellationToken);

    public TransferResult Run(TransferJob job, IProgress<TransferProgress>? progress = null, CancellationToken cancellationToken = default)
    {
        int done = 0, succeeded = 0, skipped = 0;
        var errors = new List<string>();

        foreach (var rawSource in job.Sources)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var source = Path.TrimEndingDirectorySeparator(Path.GetFullPath(rawSource));
            var name = Path.GetFileName(source);
            progress?.Report(new TransferProgress(done, job.Sources.Count, name));

            try
            {
                bool isDirectory = Directory.Exists(source);
                if (!isDirectory && !File.Exists(source))
                {
                    throw new FileNotFoundException("來源已不存在。", source);
                }
                if (isDirectory && PathUtils.IsSameOrInsideResolved(job.DestinationDirectory, source))
                {
                    throw new IOException("不能把資料夾放進它自己裡面。");
                }

                var target = Path.Combine(job.DestinationDirectory, name);
                bool sameItem = PathUtils.AreSame(source, target);

                if (sameItem && job.Kind == TransferKind.Move)
                {
                    skipped++;
                }
                else if (sameItem || !PathUtils.Exists(target))
                {
                    if (sameItem) target = Path.Combine(job.DestinationDirectory, PathUtils.UniqueName(job.DestinationDirectory, name, isDirectory));
                    Transfer(job.Kind, source, target, isDirectory, cancellationToken);
                    succeeded++;
                }
                else
                {
                    switch (job.Policy)
                    {
                        case ConflictPolicy.Skip:
                            skipped++;
                            break;
                        case ConflictPolicy.KeepBoth:
                            target = Path.Combine(job.DestinationDirectory, PathUtils.UniqueName(job.DestinationDirectory, name, isDirectory));
                            Transfer(job.Kind, source, target, isDirectory, cancellationToken);
                            succeeded++;
                            break;
                        case ConflictPolicy.Overwrite:
                            ReplaceExisting(job.Kind, source, target, isDirectory, cancellationToken);
                            succeeded++;
                            break;
                    }
                }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                errors.Add($"{name}：{ex.Message}");
            }

            done++;
        }

        progress?.Report(new TransferProgress(done, job.Sources.Count, null));
        return new TransferResult(succeeded, skipped, errors);
    }

    /// <summary>
    /// 覆蓋：先把來源完整放到暫存名稱，成功後才把舊項目改名備份、換上新項目，最後刪除備份。
    /// 任何一步失敗都會還原，舊項目不會因為來源讀取失敗而遺失。
    /// </summary>
    private static void ReplaceExisting(TransferKind kind, string source, string target, bool isDirectory, CancellationToken ct)
    {
        var directory = Path.GetDirectoryName(target)!;
        var staging = Path.Combine(directory, ".wp-staging-" + Guid.NewGuid().ToString("N"));
        SourceCleanupException? cleanupFailure = null;
        try
        {
            Transfer(kind, source, staging, isDirectory, ct);
        }
        catch (SourceCleanupException ex)
        {
            // 暫存複本是完整的，繼續完成替換；來源殘留留給使用者處理。
            cleanupFailure = ex;
        }
        catch
        {
            TryDelete(staging);
            throw;
        }

        var backup = Path.Combine(directory, ".wp-backup-" + Guid.NewGuid().ToString("N"));
        try
        {
            MoveItem(target, backup);
        }
        catch
        {
            Unstage(kind, staging, source);
            throw;
        }

        try
        {
            MoveItem(staging, target);
        }
        catch
        {
            TryMove(backup, target);
            Unstage(kind, staging, source);
            throw;
        }

        TryDelete(backup);
        if (cleanupFailure is not null) throw cleanupFailure;
    }

    private static void Unstage(TransferKind kind, string staging, string source)
    {
        if (kind == TransferKind.Copy) TryDelete(staging);
        else TryMove(staging, source);
    }

    private static void MoveItem(string from, string to)
    {
        if (Directory.Exists(from)) Directory.Move(from, to);
        else File.Move(from, to);
    }

    private static void TryMove(string from, string to)
    {
        try
        {
            if (PathUtils.Exists(from)) MoveItem(from, to);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
        }
    }

    private static void TryDelete(string path)
    {
        try
        {
            if (Directory.Exists(path)) Directory.Delete(path, recursive: true);
            else if (File.Exists(path)) File.Delete(path);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
        }
    }

    private static void Transfer(TransferKind kind, string source, string target, bool isDirectory, CancellationToken ct)
    {
        if (!isDirectory)
        {
            if (kind == TransferKind.Copy) File.Copy(source, target, overwrite: false);
            else File.Move(source, target, overwrite: false);
            return;
        }

        bool sameVolume = string.Equals(Path.GetPathRoot(source), Path.GetPathRoot(target), StringComparison.OrdinalIgnoreCase);
        if (kind == TransferKind.Move && sameVolume)
        {
            Directory.Move(source, target);
            return;
        }

        // 資料夾複製（或跨磁碟移動）先複製到暫存名稱，全部成功才改成正式名稱；
        // 中途失敗就刪掉暫存，目的地不會留下不完整的資料夾。
        var staging = Path.Combine(Path.GetDirectoryName(target)!, ".wp-staging-" + Guid.NewGuid().ToString("N"));
        try
        {
            CopyDirectory(source, staging, ct);
            Directory.Move(staging, target);
        }
        catch
        {
            TryDelete(staging);
            throw;
        }

        if (kind == TransferKind.Move)
        {
            try
            {
                Directory.Delete(source, recursive: true);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                // 複本已經完整放到目的地，只是來源刪不乾淨：保留複本，回報來源需要手動清理。
                throw new SourceCleanupException($"已完整複製到目的地，但無法刪除來源：{ex.Message}", ex);
            }
        }
    }

    /// <summary>跨磁碟移動時，目的地已完整，但來源沒刪乾淨。</summary>
    private sealed class SourceCleanupException(string message, Exception inner) : IOException(message, inner);

    private static void CopyDirectory(string source, string target, CancellationToken ct)
    {
        Directory.CreateDirectory(target);
        foreach (var file in Directory.EnumerateFiles(source))
        {
            ct.ThrowIfCancellationRequested();
            File.Copy(file, Path.Combine(target, Path.GetFileName(file)), overwrite: false);
        }
        foreach (var dir in Directory.EnumerateDirectories(source))
        {
            ct.ThrowIfCancellationRequested();
            var destination = Path.Combine(target, Path.GetFileName(dir));
            var info = new DirectoryInfo(dir);
            if (info.Attributes.HasFlag(FileAttributes.ReparsePoint))
            {
                // 連結資料夾（junction / symlink）保留成連結，不跟進去，避免指回上層時無限遞迴。
                CopyLink(info, destination);
                continue;
            }
            CopyDirectory(dir, destination, ct);
        }
    }

    private static void CopyLink(DirectoryInfo link, string destination)
    {
        var linkTarget = link.LinkTarget
            ?? throw new IOException($"「{link.Name}」是無法辨識的連結資料夾，目前不支援複製。");
        try
        {
            Directory.CreateSymbolicLink(destination, linkTarget);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            throw new IOException($"「{link.Name}」是連結資料夾，無法建立對應的連結（可能需要開發人員模式或系統管理員權限）。", ex);
        }
    }
}
