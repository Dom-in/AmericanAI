# AmericanAI build progress monitor.
# A small always-on-top window that shows what is being built, by whom, and
# what remains. It only reads status.json (next to this script) and refreshes
# every 3 seconds. Close it with the X button; start it again with
# Start-ProgressMonitor.cmd.
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase

$statusPath = Join-Path $PSScriptRoot 'status.json'

[xml]$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="AmericanAI build progress" Width="400" Height="640" MinWidth="320" MinHeight="300"
        Topmost="True" WindowStyle="None" AllowsTransparency="True" Background="Transparent"
        ResizeMode="CanResizeWithGrip" ShowInTaskbar="True" FontFamily="Segoe UI Variable Text, Segoe UI" FontSize="12.5">
  <Border Background="#F2111418" BorderBrush="#2A3340" BorderThickness="1" CornerRadius="8">
    <Grid>
      <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="*"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
      <Grid x:Name="TitleBar" Background="Transparent" Margin="14,10,8,6">
        <Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
        <StackPanel>
          <TextBlock Text="AMERICANAI" Foreground="#E8ECF1" FontWeight="SemiBold" FontSize="13"/>
          <TextBlock x:Name="Headline" Foreground="#8FA0B3" TextWrapping="Wrap" Margin="0,2,0,0"/>
        </StackPanel>
        <Button x:Name="PinBtn" Grid.Column="1" Content="Pinned" ToolTip="Toggle always on top" Width="58" Height="24" Margin="6,0,4,0"
                Background="#1B2430" Foreground="#C9D3DE" BorderBrush="#2A3340" VerticalAlignment="Top"/>
        <Button x:Name="CloseBtn" Grid.Column="2" Content="X" ToolTip="Close" Width="26" Height="24"
                Background="#1B2430" Foreground="#C9D3DE" BorderBrush="#2A3340" VerticalAlignment="Top"/>
      </Grid>
      <ScrollViewer Grid.Row="1" VerticalScrollBarVisibility="Auto" Margin="14,0,6,0">
        <StackPanel x:Name="Body" Margin="0,0,8,8"/>
      </ScrollViewer>
      <TextBlock x:Name="Footer" Grid.Row="2" Foreground="#5E6C7C" FontSize="11" Margin="14,4,24,8"/>
    </Grid>
  </Border>
</Window>
'@

$window = [Windows.Markup.XamlReader]::Load((New-Object System.Xml.XmlNodeReader $xaml))
$headline = $window.FindName('Headline'); $body = $window.FindName('Body'); $footer = $window.FindName('Footer')
$window.FindName('TitleBar').Add_MouseLeftButtonDown({ $window.DragMove() })
$window.FindName('CloseBtn').Add_Click({ $window.Close() })
$pin = $window.FindName('PinBtn')
$pin.Add_Click({
    $window.Topmost = -not $window.Topmost
    $pin.Content = if ($window.Topmost) { 'Pinned' } else { 'Pin' }
})

# Start in the top-right corner of the primary screen.
$area = [System.Windows.SystemParameters]::WorkArea
$window.Left = $area.Right - $window.Width - 16
$window.Top = $area.Top + 16

function New-Brush([string]$hex) { (New-Object Windows.Media.BrushConverter).ConvertFromString($hex) }

function Add-Section([string]$title, [string]$count) {
    $t = New-Object Windows.Controls.TextBlock
    $t.Text = if ($count) { "$title  ($count)" } else { $title }
    $t.Foreground = New-Brush '#7C8B9B'; $t.FontSize = 11; $t.FontWeight = 'SemiBold'
    $t.Margin = '0,12,0,4'
    [void]$body.Children.Add($t)
}

function Add-Row([string]$dotColor, [string]$text, [string]$sub, [string]$textColor) {
    $g = New-Object Windows.Controls.Grid
    $c1 = New-Object Windows.Controls.ColumnDefinition; $c1.Width = 16
    $c2 = New-Object Windows.Controls.ColumnDefinition
    [void]$g.ColumnDefinitions.Add($c1); [void]$g.ColumnDefinitions.Add($c2)
    $dot = New-Object Windows.Shapes.Ellipse
    $dot.Width = 7; $dot.Height = 7; $dot.Fill = New-Brush $dotColor
    $dot.VerticalAlignment = 'Top'; $dot.HorizontalAlignment = 'Left'; $dot.Margin = '0,6,0,0'
    [void]$g.Children.Add($dot)
    $sp = New-Object Windows.Controls.StackPanel
    [Windows.Controls.Grid]::SetColumn($sp, 1)
    $t = New-Object Windows.Controls.TextBlock
    $t.Text = $text; $t.TextWrapping = 'Wrap'; $t.Foreground = New-Brush $textColor
    [void]$sp.Children.Add($t)
    if ($sub) {
        $s = New-Object Windows.Controls.TextBlock
        $s.Text = $sub; $s.TextWrapping = 'Wrap'; $s.Foreground = New-Brush '#7C8B9B'; $s.FontSize = 11.5
        [void]$sp.Children.Add($s)
    }
    [void]$g.Children.Add($sp)
    $g.Margin = '0,2,0,3'
    [void]$body.Children.Add($g)
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$script:live = @()
$script:liveAt = $null
$script:liveDirty = $false

# Walk a folder for source files without entering build output, dependencies
# or linked folders (build output is linked to another drive and is huge).
function Get-SourceFiles([string]$root) {
    $skip = @('target', 'node_modules', 'dist', 'gen', '.git')
    $exts = @('.rs', '.ts', '.tsx', '.css', '.sql')
    $out = New-Object System.Collections.Generic.List[System.IO.FileInfo]
    $stack = New-Object System.Collections.Generic.Stack[string]
    $stack.Push($root)
    while ($stack.Count -gt 0) {
        $dir = New-Object System.IO.DirectoryInfo ($stack.Pop())
        try {
            foreach ($sub in $dir.GetDirectories()) {
                if ($skip -contains $sub.Name) { continue }
                if ($sub.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
                $stack.Push($sub.FullName)
            }
            foreach ($f in $dir.GetFiles()) { if ($exts -contains $f.Extension) { $out.Add($f) } }
        } catch { }
    }
    return $out
}

# Measured directly from the source tree once a minute: nothing here is typed by hand.
function Update-Live {
    $areas = @()
    $dirs = @(Get-ChildItem (Join-Path $repoRoot 'crates') -Directory -ErrorAction SilentlyContinue)
    $desktop = Join-Path $repoRoot 'apps\desktop'
    if (Test-Path $desktop) { $dirs += Get-Item $desktop }
    foreach ($d in $dirs) {
        $files = @(Get-SourceFiles $d.FullName)
        if ($files.Count -eq 0) { continue }
        $lines = 0
        foreach ($f in $files) { try { $lines += [IO.File]::ReadAllLines($f.FullName).Count } catch { } }
        $last = ($files | Sort-Object LastWriteTime -Descending | Select-Object -First 1).LastWriteTime
        $areas += [pscustomobject]@{ Name = $d.Name; Files = $files.Count; Lines = $lines; Last = $last }
    }
    $script:live = $areas | Sort-Object Last -Descending
    $script:liveAt = Get-Date
    $script:liveDirty = $true
}

function Format-Ago([datetime]$t) {
    $d = (Get-Date) - $t
    if ($d.TotalSeconds -lt 90) { return 'changed just now' }
    if ($d.TotalMinutes -lt 60) { return "changed $([int]$d.TotalMinutes) min ago" }
    if ($d.TotalHours -lt 24) { return "changed $([int]$d.TotalHours) h ago" }
    return "changed $([int]$d.TotalDays) d ago"
}

$script:lastRaw = ''
function Update-View {
    try {
        if (-not (Test-Path $statusPath)) { $footer.Text = 'Waiting for status.json'; return }
        $raw = [IO.File]::ReadAllText($statusPath)
        if ($raw -eq $script:lastRaw -and -not $script:liveDirty) { return }
        $script:liveDirty = $false
        $s = $raw | ConvertFrom-Json   # throws on a half-written file: keep the previous view
        $script:lastRaw = $raw
        $headline.Text = $s.headline
        $body.Children.Clear()

        if ($s.lead) {
            Add-Section 'LEAD (CLAUDE) IS WORKING ON' ''
            foreach ($l in $s.lead) { Add-Row '#4DA3FF' $l '' '#E8ECF1' }
        }
        if ($s.agents) {
            $active = @($s.agents | Where-Object { $_.status -eq 'working' }).Count
            Add-Section 'AGENTS' "$active working of $(@($s.agents).Count)"
            foreach ($a in @($s.agents | Where-Object { $_.status -ne 'done' })) {
                $color = switch ($a.status) { 'working' { '#4DA3FF' } 'done' { '#3FB984' } 'failed' { '#E5604D' } default { '#7C8B9B' } }
                Add-Row $color "$($a.name) - $($a.status)" $a.task '#E8ECF1'
            }
        }
        if ($script:live) {
            $total = ($script:live | Measure-Object Lines -Sum).Sum
            Add-Section 'LIVE CODE ACTIVITY' ("{0:N0} lines, measured every minute" -f $total)
            foreach ($a in $script:live) {
                $recent = ((Get-Date) - $a.Last).TotalMinutes -lt 3
                $color = if ($recent) { '#4DA3FF' } else { '#56616E' }
                Add-Row $color $a.Name ("{0} files, {1:N0} lines, {2}" -f $a.Files, $a.Lines, (Format-Ago $a.Last)) '#E8ECF1'
            }
        }
        if ($s.remaining) {
            Add-Section 'LEFT TO FINISH' "$(@($s.remaining).Count)"
            foreach ($r in $s.remaining) { Add-Row '#56616E' $r '' '#C9D3DE' }
        }
        if ($s.done) {
            Add-Section 'COMPLETED AND TESTED' "$(@($s.done).Count)"
            foreach ($d in $s.done) { Add-Row '#3FB984' $d '' '#9FB0C0' }
        }
        $liveText = if ($script:liveAt) { $script:liveAt.ToString('HH:mm:ss') } else { 'pending' }
        $footer.Text = "Plan updated $($s.updated)  |  live scan $liveText"
    } catch {
        # Leave the last good view in place; the file is rewritten atomically so this is rare.
        $footer.Text = "Could not read status: $($_.Exception.Message)"
    }
}

$timer = New-Object Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromSeconds(3)
$timer.Add_Tick({ Update-View })
$liveTimer = New-Object Windows.Threading.DispatcherTimer
$liveTimer.Interval = [TimeSpan]::FromSeconds(60)
$liveTimer.Add_Tick({ Update-Live; Update-View })
Update-Live
Update-View
$timer.Start()
$liveTimer.Start()
[void]$window.ShowDialog()
$timer.Stop()
$liveTimer.Stop()
