namespace Waypoint.Core;

/// <summary>檔案作業佇列：一次只執行一個作業，其餘依序排隊，避免多個大量複製互搶磁碟。</summary>
public sealed class TransferQueue
{
    private readonly FileTransferService _service;
    private readonly SemaphoreSlim _gate = new(1, 1);
    private int _pending;

    public TransferQueue(FileTransferService service)
    {
        _service = service;
    }

    /// <summary>排隊中與執行中的作業數。</summary>
    public int Pending => Volatile.Read(ref _pending);

    public async Task<TransferResult> RunAsync(TransferJob job, IProgress<TransferProgress>? progress = null, CancellationToken cancellationToken = default)
    {
        Interlocked.Increment(ref _pending);
        try
        {
            await _gate.WaitAsync(cancellationToken).ConfigureAwait(false);
            try
            {
                return await _service.RunAsync(job, progress, cancellationToken).ConfigureAwait(false);
            }
            finally
            {
                _gate.Release();
            }
        }
        finally
        {
            Interlocked.Decrement(ref _pending);
        }
    }
}
