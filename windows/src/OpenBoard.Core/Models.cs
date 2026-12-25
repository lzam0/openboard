using System.Text.Json;
using System.Text.Json.Serialization;

namespace OpenBoard.Core;


public enum TaskStatus { Backlog, Todo, Doing, Done }

public enum Priority { None, Low, Medium, High, Urgent }

public enum TaskKind { Task, Bug, Feature, Improvement }

public enum ThemeMode { Auto, Light, Dark }

public enum PinKind { Task, Cycle, Module }

public enum LinkKind { Blocks, Relates, Evidence }

public enum ImportMode { Replace, Merge }

/// Where an agent is with a work item. Working and blocked hold it; the core writes `None` as "".
[JsonConverter(typeof(AgentSessionConverter))]
public enum AgentSession { None, Working, Blocked, Idle }

public sealed class AgentSessionConverter : JsonConverter<AgentSession>
{
    public override AgentSession Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
        reader.GetString() switch
        {
            "working" => AgentSession.Working,
            "blocked" => AgentSession.Blocked,
            "idle" => AgentSession.Idle,
            _ => AgentSession.None,
        };

    public override void Write(Utf8JsonWriter writer, AgentSession value, JsonSerializerOptions options) =>
        writer.WriteStringValue(value switch
        {
            AgentSession.Working => "working",
            AgentSession.Blocked => "blocked",
            AgentSession.Idle => "idle",
            _ => "",
        });
}

public sealed record Project
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public string Notes { get; set; } = "";
    public bool Archived { get; set; }
    public long SortOrder { get; set; }
    public long CreatedAt { get; set; }
    public string Key { get; set; } = "";
    public string Icon { get; set; } = "";
    public string Color { get; set; } = "";
    public List<string> ThemeColors { get; set; } = new();
    public ThemeMode ThemeMode { get; set; }
    public long ThemeIntensity { get; set; } = 50;
    public long ThemeGrain { get; set; }

    public bool Same(Project? other) => other is not null && Json.Same(this, other);
}

public sealed record Pin
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public PinKind Kind { get; set; }
    public string ItemId { get; set; } = "";
    public long SortOrder { get; set; }
}

public sealed record ItemLink
{
    public string Id { get; set; } = "";
    public string SourceItem { get; set; } = "";
    public LinkKind Kind { get; set; }
    public string? TargetItem { get; set; }
    public string? TargetRef { get; set; }
    public long CreatedAt { get; set; }
}

public sealed record Attachment
{
    public string Id { get; set; } = "";
    public string TaskId { get; set; } = "";
    public string Filename { get; set; } = "";
    public string StorageKey { get; set; } = "";
    public string MimeType { get; set; } = "application/octet-stream";
    public long SizeBytes { get; set; }
    public long CreatedAt { get; set; }
}

public sealed record Cycle
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public string Name { get; set; } = "";
    public string StartDate { get; set; } = "";
    public string EndDate { get; set; } = "";
    public long SortOrder { get; set; }
    public string Goal { get; set; } = "";
    public long? CompletedAt { get; set; }
}

public sealed record Module
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public string Name { get; set; } = "";
    public string Description { get; set; } = "";
    public long SortOrder { get; set; }
}

public sealed record TaskLabel
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public string Name { get; set; } = "";
    public string Color { get; set; } = "";
    public long SortOrder { get; set; }
}

public sealed record Lane
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public string Name { get; set; } = "";
    public TaskStatus Status { get; set; }
    public long SortOrder { get; set; }
}

public sealed record CommitDetails(string Id, string Repository, string Text, string? GithubUrl);

public sealed record TaskItem
{
    public string Id { get; set; } = "";
    public string ProjectId { get; set; } = "";
    public string LaneId { get; set; } = "";
    public long Number { get; set; }
    public string Title { get; set; } = "";
    public string Notes { get; set; } = "";
    public TaskStatus Status { get; set; }
    public Priority Priority { get; set; }
    public string? DueDate { get; set; }
    public long SortOrder { get; set; }
    public long CreatedAt { get; set; }
    public long? CompletedAt { get; set; }
    public string? CommitId { get; set; }
    public string? CommitDate { get; set; }
    public List<string> LabelIds { get; set; } = new();
    public TaskKind Kind { get; set; }
    public string? CycleId { get; set; }
    public string? ModuleId { get; set; }
    public long? ArchivedAt { get; set; }
    /// The agent that holds the work item or held it last, like "claude". Only the claim and
    /// release calls change it and `AgentSession`; saving a task leaves them alone.
    public string Agent { get; set; } = "";
    // On the property too: the options' JsonStringEnumConverter would win over the enum's attribute.
    [JsonConverter(typeof(AgentSessionConverter))]
    public AgentSession AgentSession { get; set; }

    public bool Same(TaskItem? other) => other is not null && Json.Same(this, other);
}

public sealed record TaskChange
{
    public long Seq { get; set; }

    /// Whether the core can set this entry's value back. The rest (creation, claims, links, a new number) only tell what happened.
    [System.Text.Json.Serialization.JsonIgnore]
    public bool CanRestore => Seq > 0 && Outcome != "refused" && Field is "title" or "notes" or "type" or "priority" or "status" or "labels" or "due date"
        or "module" or "cycle" or "commit ID" or "archived" or "restored" or "deleted";

    public string TaskId { get; set; } = "";
    public long At { get; set; }
    public string Field { get; set; } = "";
    public string OldValue { get; set; } = "";
    public string NewValue { get; set; } = "";
    public string Actor { get; set; } = "";
    /// What became of a change from another device: "applied", or "older" and "refused", which weren't written. Empty for one made here.
    public string Outcome { get; set; } = "";

    /// The entries a revert would do something for: not the newest of its field, whose value is the one there now.
    public static HashSet<long> Revertible(IEnumerable<TaskChange> history)
    {
        var current = new HashSet<string>();
        var result = new HashSet<long>();
        foreach (var change in history.OrderByDescending(change => change.Seq))
        {
            // Archiving and restoring are the two ends of one thing.
            var written = change.Outcome is not ("older" or "refused" or "discarded");
            var isCurrent = written && current.Add(change.Field == "restored" ? "archived" : change.Field);
            if (change.CanRestore && (!isCurrent || change.Field == "deleted")) result.Add(change.Seq);
        }
        return result;
    }
}

public sealed record NewProject
{
    public string Name { get; set; } = "";
    public string Key { get; set; } = "";
    public string Icon { get; set; } = "";
    public string Color { get; set; } = "";
    public List<string> ThemeColors { get; set; } = new();
    public ThemeMode ThemeMode { get; set; }
    public long ThemeIntensity { get; set; } = 50;
    public long ThemeGrain { get; set; }
}

public sealed record SearchResults
{
    public List<Project> Projects { get; set; } = new();
    public List<TaskItem> Tasks { get; set; } = new();
    public List<Module> Modules { get; set; } = new();
}

/// What backing up or restoring attachment files did; Missing are files found nowhere.
public sealed record AttachmentCopies
{
    public uint Copied { get; set; }
    public uint Missing { get; set; }
}

public sealed record ImportSummary
{
    public uint Projects { get; set; }
    public uint Tasks { get; set; }
}

public static class Json
{
    public static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        Converters = { new JsonStringEnumConverter(JsonNamingPolicy.SnakeCaseLower) },
        DefaultIgnoreCondition = JsonIgnoreCondition.Never,
    };

    public static string Write<T>(T value) => JsonSerializer.Serialize(value, Options);

    public static T Read<T>(string json) => JsonSerializer.Deserialize<T>(json, Options)
        ?? throw new CoreException(CoreErrorKind.Storage, "The store answered with nothing.");

    public static bool Same<T>(T a, T b) => Write(a) == Write(b);

    public static T Copy<T>(T value) => Read<T>(Write(value));
}
