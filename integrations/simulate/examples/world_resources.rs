//! Standalone host for the native Simulate world resources panel.

use earth3d_publish::{
    PublishError,
    library::{
        Library,
        route::{Options, Waypoint, read_geojson_blocking},
    },
};
use earth3d_simulate::{
    BaseEarth, ResourceAccess,
    panel::{PanelJob, PanelSnapshot, ResourcePanel},
};
use sim_render::{DirectVectorDraw, FrameOutcome, Renderer};
use std::{env, error::Error, path::PathBuf, sync::Arc, time::Duration};
use tokio::{runtime::Handle, task::JoinHandle};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

type Failure = Box<dyn Error>;
type Reply = Result<PanelSnapshot, PublishError>;

struct Config {
    root: PathBuf,
    trust: PathBuf,
    index: Option<PathBuf>,
    publisher: Option<String>,
    limit: u64,
    route: Option<Vec<Waypoint>>,
}

impl Config {
    fn load_blocking() -> Result<Self, Failure> {
        let root = env::var_os("SIMULATE_EARTH3D_ROOT")
            .map(PathBuf::from)
            .ok_or("set SIMULATE_EARTH3D_ROOT to the shared library directory")?;
        let trust = env::var_os("SIMULATE_EARTH3D_TRUST")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("keys"));
        let publisher = if env::var_os("SIMULATE_OFFLINE_SCENERY").is_some() {
            None
        } else {
            env::var("SIMULATE_EARTH3D_PUBLISHER")
                .ok()
                .filter(|s| !s.trim().is_empty())
        };
        let limit = env::var("SIMULATE_EARTH3D_TRANSFER_BYTES")
            .ok()
            .map(|value| value.parse::<u64>())
            .transpose()?
            .unwrap_or(64 * 1024 * 1024);
        Ok(Self {
            root,
            trust,
            publisher,
            limit,
            route: env::var_os("SIMULATE_EARTH3D_ROUTE")
                .map(PathBuf::from)
                .as_deref()
                .map(read_geojson_blocking)
                .transpose()?,
            index: env::var_os("SIMULATE_EARTH3D_INDEX").map(PathBuf::from),
        })
    }

    fn run_blocking(&self, job: PanelJob) -> Reply {
        let library = Library::new(&self.root, &self.trust);
        let access = self
            .publisher
            .as_deref()
            .map_or(ResourceAccess::Offline, |base| ResourceAccess::Publisher {
                base,
                transfer_bytes: self.limit,
            });
        job.run_blocking(&library, self.index.as_deref(), access)
    }
}

struct App {
    config: Arc<Config>,
    ui: ResourcePanel,
    surface: Option<(Arc<Window>, Renderer)>,
    cursor: Option<[f32; 2]>,
    proxy: EventLoopProxy<Reply>,
    runtime: Handle,
    worker: Option<JoinHandle<()>>,
    failure: Option<Failure>,
    check: bool,
}

impl App {
    fn dispatch(&mut self, job: PanelJob) {
        let config = self.config.clone();
        let proxy = self.proxy.clone();
        self.worker = Some(self.runtime.spawn_blocking(move || {
            proxy.send_event(config.run_blocking(job)).ok();
        }));
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result<(), Failure> {
        let attrs = Window::default_attributes()
            .with_title("Simulate / World resources")
            .with_inner_size(LogicalSize::new(1120., 680.))
            .with_min_inner_size(LogicalSize::new(820., 500.));
        let window = Arc::new(events.create_window(attrs)?);
        let [w, h] = window.inner_size().into();
        let renderer = pollster::block_on(Renderer::new(window.clone(), w, h))?;
        window.request_redraw();
        self.surface = Some((window, renderer));
        let job = match &self.config.route {
            Some(points) => self.ui.load_route(
                points.clone(),
                Options {
                    fit_quota: true,
                    ..Options::default()
                },
            ),
            None => self.ui.reload(),
        };
        if let Some(job) = job {
            self.dispatch(job);
        }
        Ok(())
    }

    fn draw(&mut self, events: &ActiveEventLoop) -> Result<(), Failure> {
        let Some((window, renderer)) = &mut self.surface else {
            return Ok(());
        };
        let [w, h] = renderer.surface_size();
        let vertices = self
            .ui
            .draw([w, h], self.cursor, self.config.publisher.is_some())?;
        let overlay = DirectVectorDraw {
            rect_px: [0, 0, w, h],
            vertices,
            opaque_backdrop: None,
            bezel: false,
        };
        match renderer.render_composite_layered(None, &[], &[overlay], &[])? {
            FrameOutcome::Presented if self.check && self.worker.is_none() => events.exit(),
            FrameOutcome::Skipped => window.request_redraw(),
            FrameOutcome::Presented => {}
        }
        Ok(())
    }

    fn handle(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result<(), Failure> {
        let Some((window, renderer)) = &mut self.surface else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                events.exit()
            }
            WindowEvent::Resized(size) => {
                renderer.resize(size.width, size.height);
                self.cursor = None;
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.draw(events)?,
            WindowEvent::CursorMoved { position, .. } => {
                let next = Some([position.x as f32, position.y as f32]);
                if self.ui.hover_changed(self.cursor, next) {
                    window.request_redraw();
                }
                self.cursor = next;
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                window.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                window.request_redraw();
                if let Some(pixel) = self.cursor
                    && let Some(job) = self.ui.click(pixel)
                {
                    self.dispatch(job);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl ApplicationHandler<Reply> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.surface.is_none()
            && let Err(e) = self.open(events)
        {
            self.failure = Some(e);
            events.exit();
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, result: Reply) {
        self.worker = None;
        if let Some(e) = self.ui.finish(result)
            && self.check
        {
            self.failure = Some(e.into());
            events.exit();
        }
        if let Some((window, _)) = &self.surface {
            window.request_redraw();
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Err(e) = self.handle(events, event) {
            self.failure = Some(e);
            events.exit();
        }
    }
}

fn main() -> Result<(), Failure> {
    let config = Arc::new(Config::load_blocking()?);
    let events = EventLoop::<Reply>::with_user_event().build()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .thread_name("world-resources")
        .build()?;
    let mut ui = ResourcePanel::default();
    if let Some(path) = env::var_os("SIMULATE_BASE_EARTH") {
        let trust = env::var_os("SIMULATE_BASE_TRUST")
            .ok_or("set SIMULATE_BASE_TRUST for the Earth bundle")?;
        ui = ui.with_base_earth(BaseEarth::open_blocking(path.as_ref(), trust.as_ref())?);
    }
    let mut app = App {
        config,
        ui,
        surface: None,
        cursor: None,
        proxy: events.create_proxy(),
        runtime: runtime.handle().clone(),
        worker: None,
        failure: None,
        check: env::args().any(|arg| arg == "--check"),
    };
    let outcome = events.run_app(&mut app);
    runtime.shutdown_timeout(Duration::from_secs(5));
    if let Some(task) = app.worker
        && !task.is_finished()
    {
        task.abort();
        return Err("world-resources worker did not stop within five seconds".into());
    }
    outcome?;
    app.failure.map_or(Ok(()), Err)
}
