using System.Globalization;

namespace Waypoint.Core;

/// <summary>把位元組數轉成 KB、MB 等易讀格式（以 1024 為單位）。</summary>
public static class SizeFormatter
{
    private static readonly string[] Units = ["KB", "MB", "GB", "TB"];

    public static string Format(long bytes)
    {
        if (bytes < 1024) return bytes.ToString(CultureInfo.InvariantCulture) + " B";
        double value = bytes;
        int unit = -1;
        do
        {
            value /= 1024;
            unit++;
        } while (value >= 1024 && unit < Units.Length - 1);
        return value.ToString("0.#", CultureInfo.InvariantCulture) + " " + Units[unit];
    }
}
