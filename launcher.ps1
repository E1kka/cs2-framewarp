# CS2 FrameWarp launcher: edits cs2-framewarp.ini and starts/stops the app. Look follows the jaxe launcher
# (flat dark "Purple" theme, 54 px caption, rounded cards, pills, switches, accent sliders, big play button).

Add-Type -Namespace cs2fw -Name Con -MemberDefinition '[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow(); [DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int c);'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase
$inv = [Globalization.CultureInfo]::InvariantCulture

# ---- where the app is: next to this script (release zip) or the cargo build ----
$exe = @((Join-Path $PSScriptRoot 'cs2-framewarp.exe'), (Join-Path $PSScriptRoot 'target\release\cs2-framewarp.exe')) |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
    [Windows.MessageBox]::Show("cs2-framewarp.exe not found next to the launcher.`nBuild it with: cargo build --release", 'CS2 FrameWarp') | Out-Null
    exit 1
}
$ini = [IO.Path]::ChangeExtension($exe, 'ini')

# ---- settings: same keys and defaults as the app ----
$sliders = @(
    @{ Key = 'input_offset_ms'; Label = 'Input offset'; Unit = ' ms'; Min = -5; Max = 10; Step = 0.5; Def = 2
       Desc = 'Mouse time already in the captured frame. Higher = bigger warp; lower it if turns overshoot. PageUp/PageDown in game.' }
    @{ Key = 'predict_ms'; Label = 'Prediction'; Unit = ' ms'; Min = 0; Max = 16; Step = 0.5; Def = 0
       Desc = 'Guesses the mouse a few ms ahead to cover the time to the screen. Too high overshoots when you stop.' }
    @{ Key = 'mouse_smooth_percent'; Label = 'Mouse smoothing'; Unit = ' %'; Min = 0; Max = 90; Step = 5; Def = 0
       Desc = 'Calms shaky turns from uneven mouse reports. 0 is the sharpest.' }
    @{ Key = 'max_turn_deg'; Label = 'Max warp'; Unit = [string][char]0xB0; Min = 0.5; Max = 20; Step = 0.5; Def = 6
       Desc = 'Largest turn the warp shows. Bigger flicks are only partly warped; higher shows more edge fill.' }
)
$toggles = @(
    @{ Key = 'hud'; Label = 'Keep HUD still'; On = 'fix'; Off = 'warp'; Def = 'fix'
       Desc = 'HUD, crosshair and gun are learned as screen-fixed and stay put while the scene turns.' }
    @{ Key = 'filter'; Label = 'Sharp filter'; On = 'sharp'; Off = 'bilinear'; Def = 'sharp'
       Desc = 'Catmull-Rom lookup keeps turns crisp. Off is the softer bilinear.' }
    @{ Key = 'edge'; Label = 'Inpaint edges'; On = 'inpaint'; Off = 'stretch'; Def = 'inpaint'
       Desc = 'Fills the strip a turn uncovers with a blur of the edge. Off stretches the edge pixels.' }
    @{ Key = 'present_interval'; Label = 'Wait for vblank'; On = '1'; Off = '0'; Def = '0'
       Desc = 'Steadier frame pacing for a little more delay.' }
    @{ Key = 'draw_crosshair'; Label = 'Draw crosshair'; On = 'on'; Off = 'off'; Def = 'off'
       Desc = 'Adds a fixed green crosshair on top of CS2''s own.' }
    @{ Key = 'latency'; Label = 'Latency readout'; On = 'on'; Off = 'off'; Def = 'off'
       Desc = 'Shows WARP (mouse to screen for turns), GAME (the game frame''s input age) and SAVED. Home toggles it in game.' }
)
$presets = [ordered]@{
    'Ultra responsive' = @{ input_offset_ms = 2; predict_ms = 3; mouse_smooth_percent = 0; max_turn_deg = 10; present_interval = '0'
                            Desc = 'Earliest warp: 3 ms prediction, bigger max warp, no smoothing, no vblank wait. Can overshoot slightly on hard stops.' }
    'Balanced'         = @{ input_offset_ms = 2; predict_ms = 0; mouse_smooth_percent = 0; max_turn_deg = 6; present_interval = '0'
                            Desc = 'Raw mouse, no prediction. The default.' }
    'Smooth'           = @{ input_offset_ms = 2; predict_ms = 0; mouse_smooth_percent = 30; max_turn_deg = 4; present_interval = '1'
                            Desc = 'Smoothed mouse and vblank pacing: calmest picture, slightly more delay.' }
}

function Read-Ini {
    $h = @{}
    if (Test-Path $ini) {
        foreach ($l in Get-Content $ini) {
            if ($l -match '^\s*([^#=]+?)\s*=\s*(.*?)\s*$') { $h[$Matches[1]] = $Matches[2] }
        }
    }
    $h
}
function Num([string]$s) { $d = 0.0; if ([double]::TryParse(($s -replace ',', '.'), [Globalization.NumberStyles]::Float, $inv, [ref]$d)) { $d } else { $null } }
function Fmt([double]$v) { $v.ToString('0.###', $inv) }
function X([string]$s) { [Security.SecurityElement]::Escape($s) }

# ---- window ----
$rows = ($sliders | ForEach-Object {
    $k = $_.Key
    @"
<Grid Margin="0,0,0,18">
  <Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
  <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
  <TextBlock Text="$(X $_.Label)" FontWeight="SemiBold" Foreground="{StaticResource Text}"/>
  <TextBlock x:Name="v_$k" Grid.Column="1" FontFamily="Cascadia Mono, Consolas" FontWeight="SemiBold" FontSize="12.5" Foreground="{StaticResource Accent}"/>
  <TextBlock Grid.Row="1" Grid.ColumnSpan="2" Text="$(X $_.Desc)" TextWrapping="Wrap" FontSize="12" Foreground="{StaticResource Muted}" Margin="0,3,0,2"/>
  <Slider x:Name="s_$k" Grid.Row="2" Grid.ColumnSpan="2" Style="{StaticResource Sld}" Minimum="$($_.Min)" Maximum="$($_.Max)" TickFrequency="$($_.Step)" IsSnapToTickEnabled="True" SmallChange="$($_.Step)" LargeChange="$($_.Step)"/>
</Grid>
"@ }) -join "`n"
$trows = ($toggles | ForEach-Object {
    @"
<Grid Margin="0,0,0,16">
  <Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
  <StackPanel Margin="0,0,18,0">
    <TextBlock Text="$(X $_.Label)" FontWeight="SemiBold" Foreground="{StaticResource Text}"/>
    <TextBlock Text="$(X $_.Desc)" TextWrapping="Wrap" FontSize="12" Foreground="{StaticResource Muted}" Margin="0,3,0,0"/>
  </StackPanel>
  <CheckBox x:Name="t_$($_.Key)" Grid.Column="1" Style="{StaticResource Toggle}" VerticalAlignment="Center"/>
</Grid>
"@ }) -join "`n"
$pills = ($presets.Keys | ForEach-Object { "<Button Style=`"{StaticResource Pill}`" Content=`"$(X $_)`"/>" }) -join "`n"
$ver = (Select-String -Path (Join-Path $PSScriptRoot 'Cargo.toml') -Pattern '^version = "(.+)"' -ErrorAction SilentlyContinue | Select-Object -First 1).Matches.Groups[1].Value

$xaml = @"
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="CS2 FrameWarp" Width="600" Height="860" ResizeMode="CanMinimize" WindowStartupLocation="CenterScreen"
        Background="#121015" Foreground="#EEEAF2" FontFamily="Segoe UI Variable Text, Segoe UI" FontSize="13.5" UseLayoutRounding="True"
        TextOptions.TextFormattingMode="Ideal">
<WindowChrome.WindowChrome><WindowChrome CaptionHeight="54" GlassFrameThickness="0" ResizeBorderThickness="0" UseAeroCaptionButtons="False"/></WindowChrome.WindowChrome>
<Window.Resources>
  <SolidColorBrush x:Key="Bg" Color="#121015"/><SolidColorBrush x:Key="Surface" Color="#18151C"/><SolidColorBrush x:Key="Surface2" Color="#1F1B24"/>
  <SolidColorBrush x:Key="Surface3" Color="#28232F"/><SolidColorBrush x:Key="Line" Color="#2A2531"/><SolidColorBrush x:Key="Line2" Color="#3A3343"/>
  <SolidColorBrush x:Key="Text" Color="#EEEAF2"/><SolidColorBrush x:Key="Muted" Color="#A39BAD"/><SolidColorBrush x:Key="Faint" Color="#6E6778"/>
  <SolidColorBrush x:Key="Accent" Color="#B69CF5"/><SolidColorBrush x:Key="AccentFg" Color="#16121D"/><SolidColorBrush x:Key="Good" Color="#5CC08A"/>
  <SolidColorBrush x:Key="Bad" Color="#E5646A"/>
  <Style x:Key="Card" TargetType="Border">
    <Setter Property="Background" Value="{StaticResource Surface}"/><Setter Property="BorderBrush" Value="{StaticResource Line}"/>
    <Setter Property="BorderThickness" Value="1"/><Setter Property="CornerRadius" Value="16"/><Setter Property="Padding" Value="20,18,20,4"/><Setter Property="Margin" Value="0,0,0,22"/>
  </Style>
  <Style x:Key="Section" TargetType="TextBlock">
    <Setter Property="FontSize" Value="11.5"/><Setter Property="FontWeight" Value="SemiBold"/><Setter Property="Foreground" Value="{StaticResource Faint}"/><Setter Property="Margin" Value="4,0,0,10"/>
  </Style>
  <Style x:Key="WinBtn" TargetType="Button">
    <Setter Property="Width" Value="48"/><Setter Property="Height" Value="40"/><Setter Property="Foreground" Value="{StaticResource Muted}"/>
    <Setter Property="FontFamily" Value="Segoe Fluent Icons, Segoe MDL2 Assets"/><Setter Property="FontSize" Value="10.5"/><Setter Property="Focusable" Value="False"/>
    <Setter Property="WindowChrome.IsHitTestVisibleInChrome" Value="True"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Border x:Name="Bd" Background="Transparent"><ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
      <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Bd" Property="Background" Value="{StaticResource Surface2}"/><Setter Property="Foreground" Value="{StaticResource Text}"/></Trigger></ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="WinClose" TargetType="Button" BasedOn="{StaticResource WinBtn}">
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Border x:Name="Bd" Background="Transparent"><ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
      <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Bd" Property="Background" Value="#E81123"/><Setter Property="Foreground" Value="White"/></Trigger></ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="Pill" TargetType="Button">
    <Setter Property="Foreground" Value="{StaticResource Muted}"/><Setter Property="Background" Value="{StaticResource Surface3}"/><Setter Property="BorderBrush" Value="{StaticResource Line2}"/>
    <Setter Property="Cursor" Value="Hand"/><Setter Property="FontSize" Value="12.5"/><Setter Property="FontWeight" Value="SemiBold"/><Setter Property="Height" Value="34"/>
    <Setter Property="Padding" Value="16,0"/><Setter Property="Margin" Value="0,0,8,12"/><Setter Property="Focusable" Value="False"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Border x:Name="Bd" Background="{TemplateBinding Background}" BorderBrush="{TemplateBinding BorderBrush}" BorderThickness="1" CornerRadius="6" Padding="{TemplateBinding Padding}" RenderTransformOrigin="0.5,0.5">
        <ContentPresenter VerticalAlignment="Center"/></Border>
      <ControlTemplate.Triggers>
        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Bd" Property="BorderBrush" Value="{StaticResource Accent}"/><Setter Property="Foreground" Value="{StaticResource Text}"/></Trigger>
        <Trigger Property="Tag" Value="on"><Setter TargetName="Bd" Property="Background" Value="{StaticResource Accent}"/><Setter TargetName="Bd" Property="BorderBrush" Value="{StaticResource Accent}"/><Setter Property="Foreground" Value="{StaticResource AccentFg}"/></Trigger>
        <Trigger Property="IsPressed" Value="True"><Setter TargetName="Bd" Property="RenderTransform"><Setter.Value><ScaleTransform ScaleX="0.97" ScaleY="0.97"/></Setter.Value></Setter></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="Field" TargetType="TextBox">
    <Setter Property="Foreground" Value="{StaticResource Text}"/><Setter Property="CaretBrush" Value="{StaticResource Text}"/>
    <Setter Property="FontFamily" Value="Cascadia Mono, Consolas"/><Setter Property="FontSize" Value="13"/><Setter Property="SelectionBrush" Value="{StaticResource Accent}"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="TextBox">
      <Border x:Name="Bd" Background="{StaticResource Surface2}" BorderBrush="{StaticResource Line2}" BorderThickness="1" CornerRadius="6" Padding="8,7">
        <ScrollViewer x:Name="PART_ContentHost"/></Border>
      <ControlTemplate.Triggers><Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="Bd" Property="BorderBrush" Value="{StaticResource Accent}"/></Trigger></ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="Toggle" TargetType="CheckBox">
    <Setter Property="Cursor" Value="Hand"/><Setter Property="Focusable" Value="False"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="CheckBox">
      <StackPanel Orientation="Horizontal" Background="Transparent">
        <TextBlock x:Name="Lbl" Text="Off" VerticalAlignment="Center" Margin="0,0,14,0" FontWeight="SemiBold" FontSize="12.5" Foreground="{StaticResource Muted}"/>
        <Grid Width="50" Height="28">
          <Border x:Name="Track" CornerRadius="14" Background="{StaticResource Surface3}" BorderBrush="{StaticResource Line2}" BorderThickness="1"/>
          <Ellipse x:Name="Knob" Width="20" Height="20" HorizontalAlignment="Left" Margin="4,0" Fill="{StaticResource Muted}"/>
        </Grid>
      </StackPanel>
      <ControlTemplate.Triggers>
        <Trigger Property="IsChecked" Value="True">
          <Setter TargetName="Lbl" Property="Text" Value="On"/><Setter TargetName="Lbl" Property="Foreground" Value="{StaticResource Text}"/>
          <Setter TargetName="Track" Property="Background" Value="{StaticResource Accent}"/><Setter TargetName="Track" Property="BorderBrush" Value="{StaticResource Accent}"/>
          <Setter TargetName="Knob" Property="Fill" Value="{StaticResource AccentFg}"/><Setter TargetName="Knob" Property="HorizontalAlignment" Value="Right"/>
        </Trigger>
        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Track" Property="BorderBrush" Value="{StaticResource Accent}"/></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="SldFill" TargetType="RepeatButton"><Setter Property="Focusable" Value="False"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="RepeatButton">
      <Grid Background="Transparent"><Border Height="5" CornerRadius="2.5" Background="{StaticResource Accent}" VerticalAlignment="Center"/></Grid>
    </ControlTemplate></Setter.Value></Setter></Style>
  <Style x:Key="SldRest" TargetType="RepeatButton"><Setter Property="Focusable" Value="False"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="RepeatButton">
      <Grid Background="Transparent"><Border Height="5" CornerRadius="2.5" Background="{StaticResource Surface3}" VerticalAlignment="Center"/></Grid>
    </ControlTemplate></Setter.Value></Setter></Style>
  <Style x:Key="SldThumb" TargetType="Thumb"><Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Thumb">
      <Grid Width="20" Height="20" Background="Transparent"><Ellipse x:Name="E" Fill="{StaticResource Text}" Stroke="{StaticResource Accent}" StrokeThickness="4"/></Grid>
      <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="E" Property="StrokeThickness" Value="5"/></Trigger></ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter></Style>
  <Style x:Key="Sld" TargetType="Slider"><Setter Property="Cursor" Value="Hand"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Slider">
      <Grid Height="30" Background="Transparent"><Track x:Name="PART_Track">
        <Track.DecreaseRepeatButton><RepeatButton Style="{StaticResource SldFill}" Command="Slider.DecreaseLarge"/></Track.DecreaseRepeatButton>
        <Track.IncreaseRepeatButton><RepeatButton Style="{StaticResource SldRest}" Command="Slider.IncreaseLarge"/></Track.IncreaseRepeatButton>
        <Track.Thumb><Thumb Style="{StaticResource SldThumb}"/></Track.Thumb>
      </Track></Grid>
    </ControlTemplate></Setter.Value></Setter></Style>
  <Style TargetType="ScrollBar">
    <Setter Property="Width" Value="10"/><Setter Property="MinWidth" Value="10"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ScrollBar">
      <Track x:Name="PART_Track" IsDirectionReversed="True" Margin="0,4,2,4">
        <Track.Thumb><Thumb><Thumb.Template><ControlTemplate TargetType="Thumb">
          <Border x:Name="T" CornerRadius="4" Width="6" Background="{StaticResource Line2}"/>
          <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="T" Property="Background" Value="{StaticResource Faint}"/></Trigger></ControlTemplate.Triggers>
        </ControlTemplate></Thumb.Template></Thumb></Track.Thumb>
      </Track>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="PlayBtn" TargetType="Button">
    <Setter Property="Cursor" Value="Hand"/><Setter Property="Foreground" Value="{StaticResource AccentFg}"/><Setter Property="Focusable" Value="False"/>
    <Setter Property="FontFamily" Value="Segoe UI Variable Display, Segoe UI"/><Setter Property="FontSize" Value="17"/><Setter Property="FontWeight" Value="Bold"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Grid x:Name="G" RenderTransformOrigin="0.5,0.5" MinWidth="200" Height="56">
        <Border CornerRadius="10" Background="{StaticResource Accent}"/>
        <Border x:Name="Hi" CornerRadius="10" Background="White" Opacity="0"/>
        <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center" Margin="28,0"/>
      </Grid>
      <ControlTemplate.Triggers>
        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Hi" Property="Opacity" Value="0.12"/></Trigger>
        <Trigger Property="IsPressed" Value="True"><Setter TargetName="G" Property="RenderTransform"><Setter.Value><ScaleTransform ScaleX="0.975" ScaleY="0.975"/></Setter.Value></Setter></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
  <Style x:Key="PlayBtnLive" TargetType="Button" BasedOn="{StaticResource PlayBtn}">
    <Setter Property="Foreground" Value="{StaticResource Text}"/>
    <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
      <Grid x:Name="G" RenderTransformOrigin="0.5,0.5" MinWidth="200" Height="56">
        <Border CornerRadius="10" Background="{StaticResource Surface3}" BorderBrush="{StaticResource Line2}" BorderThickness="1"/>
        <Border x:Name="Hi" CornerRadius="10" Background="White" Opacity="0"/>
        <StackPanel Orientation="Horizontal" HorizontalAlignment="Center" VerticalAlignment="Center" Margin="24,0">
          <Ellipse x:Name="Dot" Width="9" Height="9" VerticalAlignment="Center" Margin="0,1,12,0" Fill="{StaticResource Good}"/>
          <ContentPresenter VerticalAlignment="Center"/>
        </StackPanel>
      </Grid>
      <ControlTemplate.Triggers>
        <EventTrigger RoutedEvent="FrameworkElement.Loaded"><BeginStoryboard><Storyboard>
          <DoubleAnimation Storyboard.TargetName="Dot" Storyboard.TargetProperty="Opacity" From="1" To="0.35" Duration="0:0:1.4" AutoReverse="True" RepeatBehavior="Forever"/>
        </Storyboard></BeginStoryboard></EventTrigger>
        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Hi" Property="Opacity" Value="0.06"/></Trigger>
        <Trigger Property="IsPressed" Value="True"><Setter TargetName="G" Property="RenderTransform"><Setter.Value><ScaleTransform ScaleX="0.975" ScaleY="0.975"/></Setter.Value></Setter></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate></Setter.Value></Setter>
  </Style>
</Window.Resources>
<Border BorderThickness="1" BorderBrush="{StaticResource Line2}" Background="{StaticResource Bg}">
<Grid>
  <Grid.RowDefinitions><RowDefinition Height="54"/><RowDefinition/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
  <Grid>
    <StackPanel Orientation="Horizontal" VerticalAlignment="Center" Margin="24,0,0,0">
      <TextBlock Text="&#xE7FC;" FontFamily="Segoe Fluent Icons, Segoe MDL2 Assets" FontSize="16" Foreground="{StaticResource Accent}" VerticalAlignment="Center" Margin="0,1,12,0"/>
      <TextBlock Text="CS2 FrameWarp" FontFamily="Segoe UI Variable Display, Segoe UI" FontSize="15" FontWeight="SemiBold" VerticalAlignment="Center"/>
      <TextBlock Text="$(X $ver)" FontFamily="Cascadia Mono, Consolas" FontSize="11.5" Foreground="{StaticResource Faint}" VerticalAlignment="Center" Margin="10,2,0,0"/>
    </StackPanel>
    <StackPanel Orientation="Horizontal" HorizontalAlignment="Right" VerticalAlignment="Top">
      <Button x:Name="MinBtn" Style="{StaticResource WinBtn}" Content="&#xE921;"/>
      <Button x:Name="CloseBtn" Style="{StaticResource WinClose}" Content="&#xE8BB;"/>
    </StackPanel>
  </Grid>
  <ScrollViewer Grid.Row="1" VerticalScrollBarVisibility="Auto">
  <StackPanel Margin="24,8,24,0">
    <TextBlock Style="{StaticResource Section}" Text="PRESET"/>
    <Border Style="{StaticResource Card}">
      <StackPanel>
        <WrapPanel x:Name="Pills">$pills</WrapPanel>
        <TextBlock x:Name="PresetDesc" TextWrapping="Wrap" FontSize="12" Foreground="{StaticResource Muted}" Margin="0,0,0,16"/>
      </StackPanel>
    </Border>
    <TextBlock Style="{StaticResource Section}" Text="GAME"/>
    <Border Style="{StaticResource Card}">
      <Grid Margin="0,0,0,16">
        <Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width="18"/><ColumnDefinition/></Grid.ColumnDefinitions>
        <Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="14"/><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/></Grid.RowDefinitions>
        <TextBlock Text="Resolution" FontWeight="SemiBold" Margin="0,0,0,6"/>
        <Grid Grid.Row="1">
          <Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width="Auto"/><ColumnDefinition/></Grid.ColumnDefinitions>
          <TextBox x:Name="W" Style="{StaticResource Field}"/>
          <TextBlock Grid.Column="1" Text="x" Foreground="{StaticResource Faint}" VerticalAlignment="Center" Margin="10,0"/>
          <TextBox x:Name="H" Grid.Column="2" Style="{StaticResource Field}"/>
        </Grid>
        <TextBlock Grid.Column="2" Text="Sensitivity" FontWeight="SemiBold" Margin="0,0,0,6"/>
        <TextBox x:Name="Sens" Grid.Column="2" Grid.Row="1" Style="{StaticResource Field}"/>
        <TextBlock Grid.Row="3" Text="m_yaw" FontWeight="SemiBold" Margin="0,0,0,6"/>
        <TextBox x:Name="Yaw" Grid.Row="4" Style="{StaticResource Field}"/>
        <TextBlock Grid.Row="3" Grid.Column="2" Text="m_pitch" FontWeight="SemiBold" Margin="0,0,0,6"/>
        <TextBox x:Name="Pitch" Grid.Row="4" Grid.Column="2" Style="{StaticResource Field}"/>
      </Grid>
    </Border>
    <TextBlock Style="{StaticResource Section}" Text="WARP"/>
    <Border Style="{StaticResource Card}"><StackPanel>$rows</StackPanel></Border>
    <TextBlock Style="{StaticResource Section}" Text="PICTURE"/>
    <Border Style="{StaticResource Card}"><StackPanel>$trows</StackPanel></Border>
  </StackPanel>
  </ScrollViewer>
  <Border Grid.Row="2" BorderThickness="0,1,0,0" BorderBrush="{StaticResource Line}" Padding="24,16,24,18">
    <Grid>
      <Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
      <TextBlock x:Name="Status" TextWrapping="Wrap" FontSize="12" Foreground="{StaticResource Muted}" VerticalAlignment="Center" Margin="0,0,18,0"
                 Text="CS2 in Fullscreen Windowed. In game: Insert toggles the warp, Home the latency readout, PageUp/PageDown nudge the input offset."/>
      <Button x:Name="Play" Grid.Column="1" Style="{StaticResource PlayBtn}" Content="START"/>
    </Grid>
  </Border>
</Grid>
</Border>
</Window>
"@

$win = [Windows.Markup.XamlReader]::Parse($xaml)
function El([string]$n) { $win.FindName($n) }
$fields = @{ width = (El 'W'); height = (El 'H'); sensitivity = (El 'Sens'); m_yaw = (El 'Yaw'); m_pitch = (El 'Pitch') }
$script:loading = $false

function Set-Preset-Highlight {
    $hit = $null
    foreach ($name in $presets.Keys) {
        $p = $presets[$name]; $ok = $true
        foreach ($s in $sliders) { if ([math]::Abs((El "s_$($s.Key)").Value - $p[$s.Key]) -gt 1e-6) { $ok = $false } }
        if (((El 't_present_interval').IsChecked -eq $true) -ne ($p.present_interval -eq '1')) { $ok = $false }
        if ($ok) { $hit = $name; break }
    }
    foreach ($b in (El 'Pills').Children) { $b.Tag = $(if ($b.Content -eq $hit) { 'on' } else { $null }) }
    (El 'PresetDesc').Text = $(if ($hit) { $presets[$hit].Desc } else { 'Custom: your own mix of the settings below.' })
}

function Load-Ui {
    $script:loading = $true
    $c = Read-Ini
    $fields.width.Text = "$($c['width'])"; $fields.height.Text = "$($c['height'])"; $fields.sensitivity.Text = "$($c['sensitivity'])"
    $fields.m_yaw.Text = $(if ($c['m_yaw']) { $c['m_yaw'] } else { '0.022' }); $fields.m_pitch.Text = $(if ($c['m_pitch']) { $c['m_pitch'] } else { '0.022' })
    foreach ($s in $sliders) {
        $v = Num $c[$s.Key]; if ($null -eq $v) { $v = $s.Def }
        $sl = El "s_$($s.Key)"; $sl.Value = [math]::Min($s.Max, [math]::Max($s.Min, $v))
        (El "v_$($s.Key)").Text = (Fmt $sl.Value) + $s.Unit
    }
    foreach ($t in $toggles) {
        $v = $c[$t.Key]; if (-not $v) { $v = $t.Def }
        (El "t_$($t.Key)").IsChecked = ($v -eq $t.On)
    }
    $script:loading = $false
    Set-Preset-Highlight
}

function Save-Ui {
    $w = 0; $h = 0
    $sens = Num $fields.sensitivity.Text; $yaw = Num $fields.m_yaw.Text; $pitch = Num $fields.m_pitch.Text
    if (-not [int]::TryParse($fields.width.Text.Trim(), [ref]$w) -or -not [int]::TryParse($fields.height.Text.Trim(), [ref]$h) -or $w -le 0 -or $h -le 0) { return 'Enter your CS2 resolution, e.g. 1920 x 1080.' }
    if (-not $sens -or $sens -le 0) { return 'Enter your CS2 sensitivity, e.g. 1.25.' }
    if (-not $yaw -or $yaw -le 0) { $yaw = 0.022 }; if (-not $pitch -or $pitch -le 0) { $pitch = 0.022 }
    $lines = @("width=$w", "height=$h", "sensitivity=$(Fmt $sens)", "m_yaw=$(Fmt $yaw)", "m_pitch=$(Fmt $pitch)")
    foreach ($s in $sliders) { $lines += "$($s.Key)=$(Fmt (El "s_$($s.Key)").Value)" }
    foreach ($t in $toggles) { $lines += "$($t.Key)=$(if ((El "t_$($t.Key)").IsChecked) { $t.On } else { $t.Off })" }
    [IO.File]::WriteAllLines($ini, [string[]]$lines)
    $null
}

foreach ($s in $sliders) {
    $sl = El "s_$($s.Key)"; $sl.Tag = $s
    $sl.Add_ValueChanged({ (El "v_$($this.Tag.Key)").Text = (Fmt $this.Value) + $this.Tag.Unit; if (-not $script:loading) { Set-Preset-Highlight } })
}
(El 't_present_interval').Add_Click({ Set-Preset-Highlight })
foreach ($b in (El 'Pills').Children) {
    $b.Add_Click({
        $p = $presets[[string]$this.Content]
        $script:loading = $true
        foreach ($s in $sliders) { (El "s_$($s.Key)").Value = $p[$s.Key] }
        (El 't_present_interval').IsChecked = ($p.present_interval -eq '1')
        $script:loading = $false
        Set-Preset-Highlight
    })
}

# ---- start / stop ----
function Get-App { Get-Process -Name 'cs2-framewarp' -ErrorAction SilentlyContinue | Select-Object -First 1 }
$script:wasRunning = $false
function Update-Play {
    $run = [bool](Get-App)
    $play = El 'Play'
    if ($run) { $play.Style = $win.FindResource('PlayBtnLive'); $play.Content = 'STOP' }
    else { $play.Style = $win.FindResource('PlayBtn'); $play.Content = 'START' }
    if ($script:wasRunning -and -not $run) { Load-Ui } # pick up offset nudged in game
    $script:wasRunning = $run
}
(El 'Play').Add_Click({
    $app = Get-App
    if ($app) { $app.Kill(); $app.WaitForExit(2000) | Out-Null; Update-Play; return }
    $err = Save-Ui
    $status = El 'Status'
    if ($err) { $status.Text = $err; $status.Foreground = $win.FindResource('Bad'); return }
    $status.Foreground = $win.FindResource('Muted')
    $status.Text = 'Running. Settings apply on the next start; turn a bit in game so the HUD gets learned.'
    Start-Process -FilePath $exe -WorkingDirectory (Split-Path $exe) | Out-Null
    Start-Sleep -Milliseconds 300
    Update-Play
})
$timer = New-Object Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(700)
$timer.Add_Tick({ Update-Play })
$timer.Start()

(El 'MinBtn').Add_Click({ $win.WindowState = 'Minimized' })
(El 'CloseBtn').Add_Click({ $win.Close() })
$win.Add_Closing({ if (-not (Get-App)) { [void](Save-Ui) } })

Load-Ui
Update-Play
[void][cs2fw.Con]::ShowWindow([cs2fw.Con]::GetConsoleWindow(), 0)
[void]$win.ShowDialog()
