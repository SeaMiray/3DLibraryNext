import {
  Box3, Box3Helper, BufferGeometry, DoubleSide, Group, Line, LoadingManager, Material, Mesh, MeshBasicMaterial, OrthographicCamera, PerspectiveCamera,
  PMREMGenerator, Points, Quaternion, Scene, SkinnedMesh, Texture, Vector3, WebGLRenderer,
  type Object3D, type WebGLRenderTarget,
} from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { MeshoptDecoder } from 'three/addons/libs/meshopt_decoder.module.js';
import { api } from './api';
import { readModelPreview } from './modelPreviewBundle';

export interface ModelViewer {
  reset: () => void;
  setView: (view: Viewpoint) => void;
  setParallel: (parallel: boolean) => void;
  setWireframe: (enabled: boolean) => void;
  setBoundsVisible: (visible: boolean) => void;
  orbit: (horizontal: number, vertical: number) => void;
  zoom: (closer: boolean) => void;
}

const directions = {
  angled: [1, .65, 1],
  front: [0, 0, 1], back: [0, 0, -1],
  right: [1, 0, 0], left: [-1, 0, 0],
  top: [0, 1, .000001], bottom: [0, -1, .000001],
} as const;
export type Viewpoint = keyof typeof directions;
export type ViewSelection = Viewpoint | 'free';

function disposeModels(scenes: Object3D[]) {
  const geometries = new Set<BufferGeometry>();
  const materials = new Set<Material>();
  const textures = new Set<Texture>();
  const bitmaps = new Set<ImageBitmap>();
  for (const scene of scenes) {
    scene.traverse((object) => {
      if (object instanceof SkinnedMesh) object.skeleton.dispose();
      if (object instanceof Mesh || object instanceof Line || object instanceof Points) {
        geometries.add(object.geometry);
        for (const material of [object.material].flat()) materials.add(material);
      }
    });
  }
  for (const material of materials) {
    for (const property of Object.values(material)) {
      if (property instanceof Texture) textures.add(property);
    }
    material.dispose();
  }
  for (const texture of textures) {
    const data = texture.source.data;
    if (typeof ImageBitmap !== 'undefined' && data instanceof ImageBitmap) bitmaps.add(data);
    texture.dispose();
  }
  for (const bitmap of bitmaps) bitmap.close();
  for (const geometry of geometries) geometry.dispose();
}

export async function openModelViewer(
  canvas: HTMLCanvasElement, id: string, revision: number, signal: AbortSignal, onContextLost: () => void,
  onViewChanged: (view: ViewSelection) => void,
): Promise<ModelViewer> {
  signal.throwIfAborted();
  const context = canvas.getContext('webgl2', { alpha: true, antialias: true });
  if (!context) throw new Error('この環境ではWebGL 2を利用できません。');
  const renderer = new WebGLRenderer({ canvas, context, alpha: true, antialias: true });
  const scene = new Scene();
  const perspective = new PerspectiveCamera(40, 1, .005, 200);
  const orthographic = new OrthographicCamera(-1, 1, 1, -1, .005, 200);
  const tangent = Math.tan(perspective.fov * Math.PI / 360);
  let camera: PerspectiveCamera | OrthographicCamera = perspective;
  const controls = new OrbitControls<PerspectiveCamera | OrthographicCamera>(camera, canvas);
  const presetOrientation = new Quaternion();
  const offset = new Vector3();
  let view: ViewSelection = 'angled';
  let fitDistance = 1;
  let halfHeight = tangent;
  let environment: WebGLRenderTarget | undefined;
  let boundsGuide: Box3Helper | undefined;
  let wireMaterial: MeshBasicMaterial | undefined;
  const originalMaterials = new Map<Mesh, Mesh['material']>();
  let models: Object3D[] = [];
  let animation = 0;
  let disposed = false;
  let ready = false;

  function requestRender() {
    if (!ready || animation || disposed || signal.aborted) return;
    animation = requestAnimationFrame(() => {
      animation = 0;
      renderer.render(scene, camera);
    });
  }

  function cameraChanged() {
    if (ready && view !== 'free' && Math.abs(camera.quaternion.dot(presetOrientation)) < .999999) {
      view = 'free';
      onViewChanged(view);
    }
    requestRender();
  }

  function setView(next: Viewpoint) {
    view = next;
    const [x, y, z] = directions[next];
    controls.target.set(0, 0, 0);
    camera.position.set(x, y, z).normalize().multiplyScalar(fitDistance);
    camera.zoom = 1;
    camera.updateProjectionMatrix();
    camera.lookAt(controls.target);
    presetOrientation.copy(camera.quaternion);
    controls.update();
    onViewChanged(view);
    requestRender();
  }

  function setParallel(parallel: boolean) {
    const next = parallel ? orthographic : perspective;
    if (camera === next) return;
    offset.subVectors(camera.position, controls.target);
    if (parallel) {
      orthographic.zoom = fitDistance / offset.length();
      offset.setLength(fitDistance);
    } else {
      offset.setLength(fitDistance / orthographic.zoom);
    }
    camera = next;
    camera.position.copy(controls.target).add(offset);
    camera.updateProjectionMatrix();
    controls.object = camera;
    controls.update();
    requestRender();
  }

  function resize() {
    const { clientWidth: width, clientHeight: height } = canvas;
    if (!width || !height) return;
    const aspect = width / height;
    perspective.aspect = aspect;
    perspective.updateProjectionMatrix();
    orthographic.left = -halfHeight * aspect;
    orthographic.right = halfHeight * aspect;
    orthographic.top = halfHeight;
    orthographic.bottom = -halfHeight;
    orthographic.updateProjectionMatrix();
    renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    renderer.setSize(width, height, false);
    requestRender();
  }

  function setWireframe(enabled: boolean) {
    if (enabled) {
      wireMaterial ??= new MeshBasicMaterial({ color: 0xb8b8b8, wireframe: true, side: DoubleSide, toneMapped: false });
    }
    for (const [mesh, material] of originalMaterials) mesh.material = enabled && wireMaterial ? wireMaterial : material;
    requestRender();
  }

  const observer = new ResizeObserver(resize);
  const contextLost = () => { if (!signal.aborted) onContextLost(); };
  function dispose() {
    if (disposed) return;
    disposed = true;
    cancelAnimationFrame(animation);
    observer.disconnect();
    canvas.removeEventListener('webglcontextlost', contextLost);
    signal.removeEventListener('abort', dispose);
    controls.removeEventListener('change', cameraChanged);
    controls.dispose();
    for (const [mesh, material] of originalMaterials) mesh.material = material;
    wireMaterial?.dispose();
    boundsGuide?.dispose();
    disposeModels(models);
    scene.clear();
    environment?.dispose();
    renderer.dispose();
    renderer.forceContextLoss();
  }

  signal.addEventListener('abort', dispose, { once: true });
  canvas.addEventListener('webglcontextlost', contextLost);
  controls.addEventListener('change', cameraChanged);
  observer.observe(canvas);
  try {
    const bytes = await api.modelPreview(id, revision);
    signal.throwIfAborted();
    const bundle = readModelPreview(bytes);
    const manager = new LoadingManager();
    manager.setURLModifier((url) => {
      const managedUrl = bundle.urls.get(url);
      if (managedUrl) return managedUrl;
      if (url.startsWith('blob:') || url.startsWith('data:')) return url;
      throw new Error('3D表示に必要な同梱ファイルが見つかりません。');
    });
    let resourceFailed = false;
    manager.onError = () => { resourceFailed = true; };
    signal.addEventListener('abort', bundle.release, { once: true });
    const loaded = await new GLTFLoader(manager).setMeshoptDecoder(MeshoptDecoder).parseAsync(bundle.model, '').finally(() => {
      signal.removeEventListener('abort', bundle.release);
      bundle.release();
    });
    if (signal.aborted) {
      disposeModels(loaded.scenes);
      throw signal.reason;
    }
    models = loaded.scenes;
    if (resourceFailed) throw new Error('3D表示に必要なテクスチャまたはメッシュを読み込めませんでした。');
    const bounds = new Box3().setFromObject(loaded.scene);
    const center = bounds.getCenter(new Vector3());
    const size = bounds.getSize(new Vector3());
    const extent = Math.max(size.x, size.y, size.z);
    if (!(extent > 0) || !Number.isFinite(extent) || !center.toArray().every(Number.isFinite)) {
      throw new Error('3D表示できる形状を読み込めませんでした。');
    }
    const model = new Group();
    const scale = 2 / extent;
    model.scale.setScalar(scale);
    model.position.copy(center).multiplyScalar(-scale);
    model.add(loaded.scene);
    scene.add(model);
    model.traverse((object) => {
      if (object instanceof Mesh) originalMaterials.set(object, object.material);
    });

    const generator = new PMREMGenerator(renderer);
    const room = new RoomEnvironment();
    try {
      environment = generator.fromScene(room, .06, .1, 100, { size: 128 });
      scene.environment = environment.texture;
    } finally {
      room.dispose();
      generator.dispose();
    }

    size.multiplyScalar(scale);
    const outerBounds = new Box3().setFromCenterAndSize(new Vector3(), size);
    boundsGuide = new Box3Helper(outerBounds, 0xe8e8e8);
    const guideMaterial = boundsGuide.material as Material;
    guideMaterial.depthTest = false;
    guideMaterial.depthWrite = false;
    guideMaterial.transparent = true;
    guideMaterial.opacity = .65;
    boundsGuide.renderOrder = 1;
    boundsGuide.visible = false;
    scene.add(boundsGuide);

    const radius = size.length() / 2;
    fitDistance = 1.12 * radius / Math.sin(perspective.fov * Math.PI / 360);
    halfHeight = fitDistance * tangent;
    controls.minDistance = radius * .24;
    controls.maxDistance = fitDistance * 7;
    controls.minZoom = fitDistance / controls.maxDistance;
    controls.maxZoom = fitDistance / controls.minDistance;
    setView('angled');
    resize();
    renderer.render(scene, camera);
    ready = true;
    return {
      reset: () => setView('angled'),
      setView,
      setParallel,
      setWireframe,
      setBoundsVisible: (visible) => {
        if (boundsGuide) boundsGuide.visible = visible;
        requestRender();
      },
      orbit: (horizontal, vertical) => { controls.rotateLeft(horizontal); controls.rotateUp(vertical); },
      zoom: (closer) => { if (closer) controls.dollyIn(.85); else controls.dollyOut(.85); },
    };
  } catch (error) {
    dispose();
    throw error;
  }
}
