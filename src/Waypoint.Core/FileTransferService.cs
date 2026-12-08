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
                if (isDirectory && PathUtils.IsSameOrInside(job.DestinationDirectory, source))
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
                            DeleteExisting(target);
                            Transfer(job.Kind, source, target, isDirectory, cancellationToken);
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

    private static void DeleteExisting(string target)
    {
        if (Directory.Exists(target)) Directory.Delete(target, recursive: true);
        else if (File.Exists(target)) File.Delete(target);
    }

    private static void Transfer(TransferKind kind, string source, string target, bool isDirectory, CancellationToken ct)
    {
        if (!isDirectory)
        {
            if (kind == TransferKind.Copy) File.Copy(source, target, overwrite: false);
            else File.Move(source, target, overwrite: false);
            return;
        }

        if (kind == TransferKind.Copy)
        {
            CopyDirectory(source, target, ct);
            return;
        }

        bool sameVolume = string.Equals(Path.GetPathRoot(source), Path.GetPathRoot(target), StringComparison.OrdinalIgnoreCase);
        if (sameVolume)
        {
            Directory.Move(source, target);
        }
        else
        {
            CopyDirectory(source, target, ct);
            Directory.Delete(source, recursive: true);
        }
    }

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
            CopyDirectory(dir, Path.Combine(target, Path.GetFileName(dir)), ct);
        }
    }
}
