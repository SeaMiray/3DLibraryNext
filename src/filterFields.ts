import type { AssetFilters, ModelFormat } from './api';

export type CatalogFilterValues = Pick<AssetFilters, 'modelFormat' | 'tags' | RangeKey>;

export const formatOptions: Record<ModelFormat, string> = {
  glb: 'GLB', gltf: 'glTF', fbx: 'FBX', obj: 'OBJ', blend: 'BLEND',
};

export const rangeFields = [
  { label: '幅', unit: 'cm', min: 'minWidthCm', max: 'maxWidthCm' },
  { label: '奥行', unit: 'cm', min: 'minDepthCm', max: 'maxDepthCm' },
  { label: '高さ', unit: 'cm', min: 'minHeightCm', max: 'maxHeightCm' },
  { label: '三角形', unit: '', min: 'minTriangles', max: 'maxTriangles' },
] as const;

export type RangeKey = (typeof rangeFields)[number]['min' | 'max'];
